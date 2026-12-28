import type { SearchCoverageView, SearchHitView, SearchOrder } from '#src/generated/protocol';

import type { CoreClient } from '#lib/core/client.svelte.js';
import { searchMessages } from '#lib/core/api/search.svelte.js';

import { queryWords } from './query-words';
import {
  parseSearchQuery,
  resolveSearchQuery,
  type ParsedQuery,
  type ResolvedQuery,
  type SearchDirectory,
  type SearchToken,
} from './search-query';

const PAGE_SIZE = 30;
const CONTEXT_LINES = 1;
// Short delay for the local desktop index. Complex filters still use the longer coalescing window.
const DEBOUNCE_MS = 200;
const LOCAL_DEBOUNCE_MS = 100;
const REFRESH_MS = 1_000;

export const MESSAGE_SEARCH_FIELD_ID = 'message-search-field';

const emptyDirectory: SearchDirectory = { rooms: [], people: [] };

// The full-text tokenizer discards punctuation. A local phrase checks the actual
// decrypted body and keeps adjacent marks together, without interpreting regexes.
function searchableParts(text: string) {
  const words: string[] = [];
  const literals: string[] = [];
  for (const part of text.split(/\s+/u)) {
    if (!part) continue;
    if (!/[\p{L}\p{N}]/u.test(part) || /[，。！？、；：…]/u.test(part)) literals.push(part);
    else words.push(part);
  }
  return { text: words.join(' '), literals };
}

export function uniqueHits(hits: SearchHitView[]): SearchHitView[] {
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- local to a single filter pass
  const ids = new Set<string>();
  return hits.filter(({ event_id }) => {
    if (ids.has(event_id)) return false;
    ids.add(event_id);
    return true;
  });
}

export interface RoomGroup {
  key: string;
  roomId: string;
  hits: SearchHitView[];
}

export class MessageSearch {
  query = $state('');
  order = $state<SearchOrder>('recent');
  hits = $state.raw<SearchHitView[]>([]);
  searching = $state(false);
  refining = $state(false);
  failed = $state(false);
  pageFailed = $state(false);
  refreshAvailable = $state(false);
  exhausted = $state(true);
  pages = $state(0);

  #core: CoreClient;
  #debounce: ReturnType<typeof setTimeout> | undefined;
  #refreshTimer: ReturnType<typeof setTimeout> | undefined;
  #coverage: SearchCoverageView | null;
  #paginated = false;
  #background = false;
  #generation = 0;
  #served = 0;
  #localPages = false;
  readonly resolved: ResolvedQuery;

  constructor(
    core: CoreClient,
    directory: () => SearchDirectory,
    private readonly canSearchServer: (roomId: string) => boolean = () => true
  ) {
    this.#core = core;
    this.#coverage = core.searchCoverage ?? null;
    // The WASM model deserializes the entire directory per query. Plain text,
    // quoted phrases and exclusions need no room or person lookup.
    this.resolved = $derived(
      resolveSearchQuery(this.query, this.parsed.tokens.length === 0 ? emptyDirectory : directory())
    );
  }

  readonly parsed: ParsedQuery = $derived(parseSearchQuery(this.query));
  readonly parts = $derived(searchableParts(this.parsed.text));
  readonly words: string[] = $derived(queryWords(this.parts.text));

  get unresolved(): SearchToken[] {
    return this.resolved.unresolved;
  }

  readonly groups: RoomGroup[] = $derived.by(() => {
    const groups: RoomGroup[] = [];

    for (const hit of this.hits) {
      const last = groups.at(-1);
      if (last?.roomId === hit.room_id) last.hits.push(hit);
      else
        groups.push({ key: `${hit.room_id}/${groups.length}`, roomId: hit.room_id, hits: [hit] });
    }

    return groups;
  });

  get runnable(): boolean {
    const { text, phrases, tokens } = this.parsed;
    return text.trim() !== '' || phrases.length > 0 || tokens.length > 0;
  }

  schedule(): void {
    clearTimeout(this.#debounce);
    clearTimeout(this.#refreshTimer);
    this.#refreshTimer = undefined;
    this.#paginated = false;
    this.refreshAvailable = false;
    this.failed = false;
    this.pageFailed = false;
    const generation = ++this.#generation;

    if (!this.runnable || this.unresolved.length > 0 || this.resolved.matches_nothing) {
      this.hits = [];
      this.searching = false;
      this.refining = false;
      this.exhausted = true;
      return;
    }

    this.searching = true;
    this.refining = true;
    const simple =
      this.parsed.text.length > 1 && this.parsed.tokens.every(({ operator }) => operator === 'in');
    const delay =
      import.meta.env.VITE_SABLE_PLUS === '1' && simple ? LOCAL_DEBOUNCE_MS : DEBOUNCE_MS;
    this.#debounce = setTimeout(() => void this.#run(generation), delay);
  }

  setOrder(order: SearchOrder): void {
    if (this.order === order) return;
    this.order = order;
    this.schedule();
  }

  async loadMore(): Promise<void> {
    if (this.searching || this.#background || this.exhausted || this.pageFailed || this.failed)
      return;

    this.#paginated = true;
    this.searching = true;
    await this.#run(this.#generation, this.#served);
  }

  async retryPage(): Promise<void> {
    if (!this.pageFailed || this.searching) return;
    this.pageFailed = false;
    await this.loadMore();
  }

  refresh(): void {
    if (
      !this.runnable ||
      this.searching ||
      this.unresolved.length > 0 ||
      this.resolved.matches_nothing
    )
      return;
    clearTimeout(this.#refreshTimer);
    this.#refreshTimer = undefined;
    this.#paginated = false;
    this.refreshAvailable = false;
    this.failed = false;
    this.pageFailed = false;
    this.searching = true;
    this.refining = true;
    void this.#run(++this.#generation, 0, true);
  }

  updateCoverage(coverage: SearchCoverageView | null): void {
    const previous = this.#coverage;
    this.#coverage = coverage;
    if (
      !coverage ||
      (previous?.documents === coverage.documents && previous.state === coverage.state)
    )
      return;
    if (!this.runnable || this.unresolved.length > 0 || this.resolved.matches_nothing) return;
    this.refreshAvailable = true;
    if (this.#refreshesQuietly()) this.#queueRefresh();
  }

  #refreshesQuietly(): boolean {
    return !this.#paginated && !this.failed && !this.pageFailed && this.hits.length < PAGE_SIZE;
  }

  #queueRefresh(): void {
    if (this.#refreshTimer !== undefined) return;
    this.#refreshTimer = setTimeout(() => {
      this.#refreshTimer = undefined;
      if (!this.refreshAvailable || !this.#refreshesQuietly()) return;
      if (this.searching || this.#background) this.#queueRefresh();
      else void this.#refreshInBackground();
    }, REFRESH_MS);
  }

  async #refreshInBackground(): Promise<void> {
    this.refreshAvailable = false;
    this.#background = true;
    try {
      await this.#run(++this.#generation, 0, true, true);
    } finally {
      this.#background = false;
    }
  }

  dispose(): void {
    clearTimeout(this.#debounce);
    clearTimeout(this.#refreshTimer);
    this.#generation += 1;
  }

  async #run(
    generation: number,
    offset = 0,
    preserveResults = false,
    quiet = false
  ): Promise<void> {
    const { text, literals } = this.parts;

    try {
      const base = this.resolved.filter;
      const filter = literals.length ? { ...base, phrases: [...base.phrases, ...literals] } : base;
      const order = this.order;
      const words = this.words;
      // In 26.12.3 explicit state-event filtering is handled by the local index.
      // false is also its default for ordinary messages. Keep the same order,
      // room, sender filters and pagination instead of reversing the oldest page.
      const read = (local: boolean) =>
        searchMessages(this.#core.rpc, text, {
          words,
          filter: local ? { ...filter, state_events: false } : filter,
          order,
          limit: PAGE_SIZE,
          offset,
          context: CONTEXT_LINES,
        });
      let local = offset > 0 && this.#localPages;
      let page = await read(local);
      if (generation !== this.#generation) return;
      // A successful zero-hit server response bypasses Rust's error fallback.
      // Try the device index once, only for the first page of a room query.
      if (
        offset === 0 &&
        page.hits.length === 0 &&
        order !== 'oldest' &&
        text.trim() &&
        filter.rooms.length === 1 &&
        filter.state_events === null &&
        this.canSearchServer(filter.rooms[0]) &&
        filter.after_ts === null &&
        filter.before_ts === null &&
        filter.pattern === null &&
        filter.pinned === null &&
        filter.in_thread === null &&
        !filter.not_rooms.length &&
        !filter.mentions.length &&
        !filter.not_mentions.length &&
        !filter.has.length &&
        !filter.not_has.length &&
        !filter.phrases.length &&
        !filter.exclude.length &&
        !filter.file_types.length &&
        !filter.not_file_types.length
      ) {
        local = true;
        page = await read(true);
        if (generation !== this.#generation) return;
      }

      if (offset === 0) {
        this.#localPages = local;
        this.hits = uniqueHits(page.hits);
      } else {
        this.#append(page.hits);
      }
      this.#served = offset + page.hits.length;
      this.exhausted = page.hits.length < PAGE_SIZE;
      this.failed = false;
      this.pageFailed = false;
      this.pages += 1;
    } catch (error) {
      console.warn('[sable search] searching messages failed', error);
      if (generation !== this.#generation) return;
      if (quiet) {
        this.refreshAvailable = true;
        return;
      }
      if (offset === 0) {
        if (!preserveResults) {
          this.hits = [];
          this.exhausted = true;
        }
        this.failed = true;
      } else {
        this.pageFailed = true;
      }
    } finally {
      if (generation === this.#generation) {
        this.searching = false;
        if (offset === 0) this.refining = false;
      }
    }
  }

  #append(hits: SearchHitView[]): void {
    this.hits = uniqueHits([...this.hits, ...hits]);
  }
}

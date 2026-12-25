<script lang="ts">
  import type { SearchOrder } from '#src/generated/protocol';
  import { afterOverlayPops } from '#lib/platform/overlay-back.svelte.js';
  import { i18n } from '#lib/i18n.js';

  import SearchView from '../search/SearchView.svelte';
  import RoomSidePanel from './RoomSidePanel.svelte';

  interface Props {
    query: string;
    modal?: boolean;
    onClose: () => void;
  }

  let { query, modal = false, onClose }: Props = $props();
  // The drawer and split layout mount different SearchView instances.
  let saved: { query: string; order: SearchOrder } | undefined;
  async function closeBeforeJump() {
    onClose();
    await afterOverlayPops();
  }
</script>

<RoomSidePanel
  title={i18n.t('common.searchMessages')}
  closeLabel={i18n.t('search.close')}
  resizeLabel={i18n.t('search.resize')}
  widthKey="sable-room-search-width"
  {modal}
  {onClose}
>
  <SearchView
    panel
    initialQuery={query}
    resume={() => saved}
    onChange={(next) => {
      saved = next;
    }}
    beforeJump={modal ? closeBeforeJump : undefined}
  />
</RoomSidePanel>

<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { useCoreClient } from '#lib/core/context.js';
  import { i18n } from '#lib/i18n.js';
  import { electronBridge } from '#lib/platform/electron.js';
  import { toasts } from '#lib/ui/toasts.svelte.js';
  import { spoilerVisibility, spoilerVisibilityKey } from './spoiler-visibility.svelte.js';
  import MediaViewer from './MediaViewer.svelte';
  import { mediaViewerState } from './media-viewer-state.svelte.js';

  const core = useCoreClient();
  const openImage = electronBridge()?.openImage;
  const original = $derived.by(() => {
    const id = mediaViewerState.eventId;
    if (!id || !openImage) return null;
    const item = mediaViewerState.items.find((entry) => entry.eventId === id);
    if (!item || (item.kind !== 'image' && item.kind !== 'sticker') || !item.source) return null;
    if (item.kind === 'image') {
      const key = spoilerVisibilityKey(id, item.source, item.spoiler);
      if (spoilerVisibility.get(key) ?? item.spoiler !== null) return null;
    }
    return item.source;
  });

  $effect(() => {
    const source = original;
    if (!source || !openImage) return;
    const eventId = mediaViewerState.eventId;
    const account = core.session?.account_id;
    let active = true;
    // Fetch the full-size data through the signed-in Matrix media pipeline,
    // including decryption. Ignore completions after navigation or account changes.
    const current = () =>
      active && account === core.session?.account_id && eventId === mediaViewerState.eventId;
    untrack(() => {
      void core.media
        .fetchMedia(source, 0, 0)
        .then((bytes) => (current() ? openImage(bytes) : undefined))
        .catch(() => {
          if (current()) toasts.error(i18n.t('timeline.systemOpenFailed'));
        })
        .finally(() => {
          if (current()) mediaViewerState.close();
        });
    });
    return () => {
      active = false;
    };
  });
  onDestroy(() => mediaViewerState.close());
</script>

{#if mediaViewerState.eventId && !original}
  <MediaViewer />
{/if}

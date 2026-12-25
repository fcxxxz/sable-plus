<script lang="ts">
  import { Dialog } from 'bits-ui';
  import type { ComponentProps } from 'svelte';
  import IdentificationCardIcon from 'phosphor-svelte/lib/IdentificationCardIcon';
  import UserPlusIcon from 'phosphor-svelte/lib/UserPlusIcon';
  import XIcon from 'phosphor-svelte/lib/XIcon';

  import { currentLocale, i18n } from '#lib/i18n.js';
  import { panelIn, panelOut, usePanelStage } from '#lib/ui/motion.js';
  import { MemberListState } from './member-list-state.svelte.js';
  import { MEMBERSHIP_FILTER_LABELS } from '#lib/rooms/member-listing.js';
  import PanelBody from '#lib/ui/primitives/PanelBody.svelte';
  import PanelHeader from '#lib/ui/primitives/PanelHeader.svelte';
  import PanelHeaderButton from '#lib/ui/primitives/PanelHeaderButton.svelte';
  import { roomPanelSize } from '../room-panel-size.svelte.js';
  import ResizeHandle from '#lib/ui/primitives/ResizeHandle.svelte';

  import JoinRequestsCard from './JoinRequestsCard.svelte';
  import MemberList from './MemberList.svelte';
  import MemberListControls from './MemberListControls.svelte';

  interface Props extends Omit<
    ComponentProps<typeof MemberList>,
    'count' | 'resultCount' | 'search' | 'filter' | 'showMatrixId'
  > {
    view?: MemberListState;
    searchable?: boolean;
    onClose?: () => void;
    onInvite?: () => void;
    modal?: boolean;
    compact?: boolean;
    title?: string;
  }

  let {
    view = new MemberListState(),
    searchable = true,
    onClose,
    onInvite,
    modal = false,
    compact = false,
    title = i18n.t('timeline.members'),
    ...list
  }: Props = $props();
  const stage = usePanelStage();

  let count = $state(0);
  let resultCount = $state<number | null>(null);
  const size = roomPanelSize('sable-members-drawer-width', 'px', 266, 224, 640);

  let countLabel = $derived(
    count === 0 && list.loading ? '' : i18n.t('timeline.memberCount', { count })
  );
  let countNumber = $derived(new Intl.NumberFormat(currentLocale()).format(count));
  let resultLabel = $derived.by(() => {
    if (resultCount === null) return '';
    if (view.search.trim() !== '') return i18n.t('timeline.memberResults', { count: resultCount });
    if (view.filter !== 'join') {
      const total = new Intl.NumberFormat(currentLocale()).format(resultCount);
      return `${i18n.t(MEMBERSHIP_FILTER_LABELS[view.filter])} · ${total}`;
    }
    return '';
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<aside
  in:panelIn|global={{ modal, stage }}
  out:panelOut|global={{ modal, stage }}
  class={['members-drawer', { compact, modal }]}
  aria-label={title}
  data-focus-region="panel"
  style:width={modal || compact ? undefined : `${size.width}px`}
  onkeydown={(event) => {
    if (modal || !onClose || event.key !== 'Escape' || event.defaultPrevented || event.isComposing)
      return;
    event.preventDefault();
    onClose();
  }}
>
  {#if !modal && !compact}
    <ResizeHandle
      value={size.width}
      min={size.min}
      max={size.max}
      label={title}
      grow="left"
      step={16}
      shiftStep={64}
      homeEnd
      onResize={size.resize}
      onCommit={size.commit}
    />
  {/if}
  {#if !compact || modal}
    <PanelHeader {modal} {title}>
      {#snippet suffix()}
        {#if modal && countLabel}
          <span class="header-count">
            <span aria-hidden="true">{countNumber}</span>
            <span class="screen-reader-only">{countLabel}</span>
          </span>
        {/if}
        {@render matrixIdToggle()}
        {#if onInvite}
          <PanelHeaderButton label={i18n.t('room.menuInvite')} onclick={onInvite}>
            <UserPlusIcon />
          </PanelHeaderButton>
        {/if}
        {#if modal}
          <Dialog.Close
            class="btn btn-ghost icon-button icon-button-small"
            aria-label={i18n.t('timeline.closeMembers')}><XIcon /></Dialog.Close
          >
        {:else if onClose}
          <PanelHeaderButton label={i18n.t('timeline.closeMembers')} onclick={onClose}>
            <XIcon />
          </PanelHeaderButton>
        {/if}
      {/snippet}
    </PanelHeader>
  {:else}
    <h2 class="screen-reader-only">{title}</h2>
  {/if}

  <PanelBody toolbar={searchable ? controls : undefined}>
    <MemberList
      {...list}
      showMatrixId={view.showMatrixId}
      search={view.search}
      filter={view.filter}
      bind:count
      bind:resultCount
    />
  </PanelBody>

  {#if !modal}
    <footer class="members-status">
      {#if compact}{@render matrixIdToggle()}{/if}
      <span class="member-total">{countLabel}</span>
      {#if resultLabel}<span class="member-results">{resultLabel}</span>{/if}
    </footer>
  {/if}
</aside>

{#snippet matrixIdToggle()}
  <PanelHeaderButton
    label={i18n.t('settings.matrixId')}
    aria-pressed={view.showMatrixId}
    onclick={() => view.toggleMatrixId()}
  >
    <IdentificationCardIcon weight={view.showMatrixId ? 'fill' : 'regular'} />
  </PanelHeaderButton>
{/snippet}

{#snippet controls()}
  {#if list.roomId && list.loadMembership}
    <JoinRequestsCard roomId={list.roomId} onAll={() => (view.filter = 'knock')} />
  {/if}
  <MemberListControls
    bind:search={view.search}
    bind:filter={view.filter}
    membership={!!list.loadMembership}
  />
{/snippet}

<style>
  .members-drawer {
    --ghost-hover: var(--bg-container-hover);
    --ghost-active: var(--bg-container-active);

    background: var(--bg-container);
    box-shadow: var(--shadow-dialog);
    color: var(--bg-on-container);
    display: flex;
    flex-direction: column;
    inset-block: 0;
    inset-inline: auto 0;
    max-width: min(22rem, 85%);
    position: absolute;
    width: 100%;
    z-index: 2;
  }

  .header-count {
    align-items: center;
    color: var(--surface-var-on-container);
    display: inline-flex;
    font-size: var(--font-size-small);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .members-status {
    align-items: center;
    border-block-start: var(--border-width) solid var(--bg-container-line);
    color: var(--surface-var-on-container);
    display: flex;
    flex: 0 0 auto;
    font-size: var(--font-size-small);
    gap: var(--space-200);
    justify-content: space-between;
    min-height: 2rem;
    padding: var(--space-100) var(--space-300);
  }

  .member-results {
    font-variant-numeric: tabular-nums;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .member-total {
    font-variant-numeric: tabular-nums;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .members-drawer :global(.resize-handle) {
    inset-inline-start: -0.25rem;
    z-index: 3;
  }

  .members-drawer.compact {
    box-shadow: none;
    height: 100%;
    min-height: 0;
    inset: auto;
    max-width: none;
    position: static;
    width: 100%;
  }

  .members-drawer:not(.compact, .modal) {
    border-inline-start: var(--border-width) solid var(--surface-container-line);
    box-shadow: none;
    flex: 0 0 auto;
    inset: auto;
    max-width: 100%;
    min-height: 0;
    position: relative;
  }
</style>

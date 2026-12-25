<script lang="ts">
  import { i18n } from '#lib/i18n.js';
  import { useRoomList } from '#lib/rooms/room-list.svelte.js';
  import Button from '#lib/ui/primitives/Button.svelte';
  import DialogFrame from '#lib/ui/primitives/DialogFrame.svelte';
  import Switch from '#lib/ui/primitives/Switch.svelte';
  import TextInput from '#lib/ui/primitives/TextInput.svelte';
  import RoomChecklist from '../RoomChecklist.svelte';

  interface Props {
    open?: boolean;
    title?: string;
    roomId: string;
    preview?: string;
    metadataLocked?: boolean;
    onForward: (toRoomIds: string[], includeMetadata: boolean) => void;
  }

  let {
    open = $bindable(false),
    title = i18n.t('timeline.forwardTitle'),
    roomId,
    preview = '',
    metadataLocked = false,
    onForward,
  }: Props = $props();
  const roomList = useRoomList();
  let search = $state('');
  let includeMetadata = $state(true);

  let selected = $state.raw<string[]>([]);
  const fieldId = $props.id();

  let available = $derived(
    roomList.rooms.filter((room) => room.state === 'joined' && room.room_kind !== 'space')
  );
  let needle = $derived(search.trim().toLowerCase());
  let targets = $derived(
    !needle
      ? available
      : available.filter((room) =>
          [room.display_name, room.room_id, room.canonical_alias, ...room.direct_targets].some(
            (name) => name?.toLowerCase().includes(needle)
          )
        )
  );
  let recipients = $derived(selected.map((id) => roomList.byId(id)));
  let valid = $derived(
    selected.length > 0 &&
      recipients.every((room) => room?.state === 'joined' && room.room_kind !== 'space')
  );
  let unprotected = $derived(
    roomList.byId(roomId)?.encrypted === false
      ? []
      : recipients.filter((room) => room?.encrypted !== true)
  );
  let confirmationKey = $derived(
    JSON.stringify([roomId, selected, unprotected.map((r) => r?.room_id)])
  );
  let confirmed = $state('');
  let needsConfirmation = $derived(unprotected.length > 0 && confirmed !== confirmationKey);

  $effect.pre(() => {
    if (confirmed && confirmed !== confirmationKey) confirmed = '';
  });

  function send(): void {
    if (!valid || needsConfirmation) return;
    const rooms = selected;
    open = false;
    search = '';
    confirmed = '';
    selected = [];
    onForward(rooms, metadataLocked || includeMetadata);
  }

  function cancel(): void {
    open = false;
    search = '';
    confirmed = '';
    selected = [];
  }
</script>

<DialogFrame bind:open variant="verification" label={title}>
  <div class="forward">
    <h2>{title}</h2>
    {#if preview}<p class="preview" dir="auto">{preview}</p>{/if}
    <TextInput
      id={fieldId}
      bind:value={search}
      placeholder={i18n.t('timeline.forwardFind')}
      aria-label={i18n.t('timeline.forwardFind')}
    />
    {#if targets.length === 0}
      <p class="empty-text">{i18n.t('common.noRoomsMatch')}</p>
    {:else}
      <RoomChecklist
        class="targets"
        rooms={targets}
        bind:selected
        label={(room) => room.display_name}
      />
    {/if}

    {#if valid}
      <div class="recipients">
        {#each recipients as room (room?.room_id)}
          {#if room}
            <button
              type="button"
              title={room.room_id}
              onclick={() => (selected = selected.filter((id) => id !== room.room_id))}
              ><bdi>{room.display_name}</bdi> ×</button
            >
          {/if}
        {/each}
      </div>
    {/if}
    {#if valid && unprotected.length}
      <div class="warning" role="alert">
        <span>{i18n.t('timeline.forwardInsecure')}</span>
        {#each unprotected as room (room?.room_id)}
          {#if room}<div><bdi>{room.display_name}</bdi> · <bdi>{room.room_id}</bdi></div>{/if}
        {/each}
        {#key confirmationKey}
          <label
            ><input
              type="checkbox"
              checked={!needsConfirmation}
              onchange={(event) => (confirmed = event.currentTarget.checked ? confirmationKey : '')}
            />
            {i18n.t('timeline.forwardAnyway')}</label
          >
        {/key}
      </div>
    {/if}
    <div class="metadata">
      <span>{i18n.t('timeline.forwardIncludeMetadata')}</span>
      <Switch
        bind:checked={includeMetadata}
        disabled={metadataLocked}
        label={i18n.t('timeline.forwardIncludeMetadata')}
      />
    </div>
    {#if metadataLocked}
      <p class="empty-text">{i18n.t('timeline.forwardMetadataPreserved')}</p>
    {/if}

    <div class="actions">
      <span class="count" aria-live="polite">
        {selected.length === 0
          ? ''
          : i18n.t('timeline.forwardSelected', { count: selected.length })}
      </span>
      <Button variant="ghost" onclick={cancel}>{i18n.t('common.cancel')}</Button>
      <Button disabled={!valid || needsConfirmation} onclick={send}>
        {i18n.t('timeline.forwardSend')}
      </Button>
    </div>
  </div>
</DialogFrame>

<style>
  .forward {
    display: grid;
    gap: var(--space-300);
    width: min(27rem, calc(100vw - 3rem));
    grid-template-columns: minmax(0, 1fr);
    max-height: 82dvh;
    overflow: auto;
  }
  .preview {
    border-inline-start: 0.2rem solid var(--primary-main);
    color: var(--surface-var-on-container);
    margin: 0;
    padding-inline-start: var(--space-200);
    white-space: nowrap;
    text-overflow: ellipsis;
    overflow: hidden;
  }
  .recipients {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-100);
  }
  .recipients button {
    background: var(--surface-container);
    color: inherit;
    border: 1px solid var(--surface-outline);
    border-radius: 1rem;
    padding: 0.2rem 0.6rem;
    cursor: pointer;
    overflow-wrap: anywhere;
  }
  .warning {
    font-size: var(--font-size-small);
    border-inline-start: 0.2rem solid #c78b24;
    padding-inline: var(--space-200);
    overflow-wrap: anywhere;
  }
  .warning label {
    display: block;
    margin-top: var(--space-100);
    cursor: pointer;
  }

  h2 {
    font-size: var(--font-size-heading);
    line-height: var(--line-height-heading);
    margin: 0;
  }

  .metadata {
    align-items: center;
    display: flex;
    gap: var(--space-300);
    justify-content: space-between;
  }

  .actions {
    align-items: center;
    display: flex;
    gap: var(--space-200);
    justify-content: flex-end;
  }

  .count {
    color: var(--surface-var-on-container);
    font-size: var(--font-size-small);
    margin-inline-end: auto;
  }
</style>

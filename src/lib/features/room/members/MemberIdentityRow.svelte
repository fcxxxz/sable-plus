<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ClassValue } from 'svelte/elements';
  import type { MemberView } from '#src/generated/protocol';

  import { useCoreClient } from '#lib/core/context.js';
  import { i18n } from '#lib/i18n.js';
  import { UserProfile } from '#lib/profile/user-profile.svelte.js';
  import { usePresenceStore } from '#lib/rooms/presence.svelte.js';
  import { resolveUserStatus } from '#lib/rooms/user-status.js';
  import Avatar from '#lib/ui/primitives/Avatar.svelte';
  import PresenceDot from '#lib/ui/primitives/PresenceDot.svelte';
  import Tooltip from '#lib/ui/primitives/Tooltip.svelte';

  import { findMember, useSenderColors } from './members.js';
  import { FOUNDER_POWER_LEVEL } from './power-tags.js';
  import SenderName from './SenderName.svelte';
  import type { PowerLevelTag } from '../settings/power-level-tags.js';

  interface Props {
    userId: string;
    members: readonly MemberView[];
    class?: ClassValue;
    onProfile?: (userId: string, anchor: HTMLElement) => void;
    showStatus?: boolean;
    showMatrixId?: boolean;
    showRole?: boolean;
    powerTag?: PowerLevelTag | null;
    trailing?: Snippet;
    secondary?: Snippet;
  }

  let {
    userId,
    members,
    class: className = '',
    onProfile,
    showStatus = false,
    showMatrixId = false,
    showRole = false,
    powerTag = null,
    trailing,
    secondary,
  }: Props = $props();
  const core = useCoreClient();
  const profileDescriptionId = $props.id();
  const presenceStore = usePresenceStore();
  const senderColors = useSenderColors();
  const profile = new UserProfile(core, () => userId);
  let member = $derived(findMember(members, userId));
  let shown = $derived(member ?? profile.current);
  let displayName = $derived(shown?.display_name?.trim() || userId);
  let avatarUrl = $derived(shown?.avatar_url ?? null);
  let colors = $derived(senderColors(userId, profile.current, { roleColor: powerTag?.color }));
  let presence = $derived(presenceStore.peek(userId));
  let presenceLabel = $derived(
    presence ? i18n.t(`presence.${presence.presence}`) : i18n.t('presence.unknown')
  );
  let role = $derived(showRole && powerTag ? powerTag.name : null);
  let roleLabel = $derived(
    role && member && member.power_level !== FOUNDER_POWER_LEVEL
      ? `${role} · ${i18n.t('room.permRoleLevel')} ${member.power_level}`
      : role
  );
  let profileLabel = $derived(
    [
      i18n.t('timeline.senderProfile', { name: displayName }),
      showStatus && userId !== displayName && userId,
      roleLabel,
      showStatus && presenceLabel,
    ]
      .filter(Boolean)
      .join(' · ')
  );
  let userStatus = $derived(showStatus ? resolveUserStatus(profile.current, presence) : null);

  function openProfile(event: MouseEvent & { currentTarget: HTMLButtonElement }): void {
    onProfile?.(userId, event.currentTarget);
  }
</script>

{#snippet identity()}
  <span class="member-identity-avatar">
    <Avatar
      src={avatarUrl}
      name={displayName}
      id={userId}
      size="small"
      decorative
      initialsAsDecoration
    />
    {#if showStatus || (presence && presence.presence !== 'offline')}
      <Tooltip label={presenceLabel}>
        {#snippet trigger({ props })}
          <span {...props} class="member-identity-presence">
            {#if presence}
              <PresenceDot presence={presence.presence} label={presenceLabel} size="medium" />
            {:else}
              <span class="unknown-presence" role="img" aria-label={presenceLabel}>?</span>
            {/if}
          </span>
        {/snippet}
      </Tooltip>
    {/if}
  </span>
  <div class="member-identity-main">
    <span class="member-identity-text">
      <span class={['member-heading', { 'id-only': showMatrixId && displayName === userId }]}>
        <SenderName {displayName} {colors} nameClass="member-name" compact />
        {#if role && roleLabel}
          <Tooltip label={roleLabel}>
            {#snippet trigger({ props })}
              <bdi {...props} class="member-role">{role}</bdi>
            {/snippet}
          </Tooltip>
        {/if}
      </span>
      {#if showMatrixId && displayName !== userId}
        <bdi class="matrix-id" dir="ltr">{userId}</bdi>
      {/if}
      {@render secondary?.()}
      {#if userStatus}
        {@const statusLabel = [userStatus?.emoji, userStatus?.text].filter(Boolean).join(' ')}
        <Tooltip label={statusLabel}>
          {#snippet trigger({ props })}
            <span {...props} class="member-identity-status">
              {#if userStatus?.emoji}<span class="member-identity-status-emoji"
                  >{userStatus.emoji}</span
                >{/if}{userStatus?.text}
            </span>
          {/snippet}
        </Tooltip>
      {/if}
    </span>
    {#if trailing}
      <span class="member-identity-trailing">{@render trailing()}</span>
    {/if}
  </div>
{/snippet}

{#if onProfile}
  <button
    type="button"
    class={['member-identity-row', 'member-identity-button', className]}
    aria-label={displayName}
    aria-describedby={profileDescriptionId}
    onclick={openProfile}
  >
    {@render identity()}
    <span id={profileDescriptionId} class="screen-reader-only">{profileLabel}</span>
  </button>
{:else}
  <div class={['member-identity-row', className]}>
    {@render identity()}
  </div>
{/if}

<style>
  .member-identity-row {
    align-items: center;
    color: inherit;
    display: flex;
    font-size: var(--font-size-label);
    gap: var(--space-300);
    min-width: 0;
    text-align: start;
    width: 100%;
  }

  .member-identity-button {
    background: transparent;
    border: 0;
    border-radius: var(--radius);
    cursor: pointer;
    font: inherit;
    padding: 0;
    position: relative;
  }

  .member-identity-button:hover {
    background: var(--surface-container);
    color: var(--surface-on-container);
  }

  .member-identity-button:focus-visible {
    outline: var(--focus-ring-width) solid var(--focus-ring);
    outline-offset: var(--focus-ring-offset);
  }

  .member-identity-avatar {
    display: inline-flex;
    flex: none;
    position: relative;
  }

  .member-identity-presence {
    display: inline-flex;
    inset-inline-end: -0.125rem;
    bottom: -0.125rem;
    position: absolute;
  }

  .unknown-presence {
    background: var(--bg-container);
    border: var(--border-width) dashed currentColor;
    border-radius: 50%;
    color: var(--surface-var-on-container);
    display: grid;
    font-size: 0.625rem;
    font-weight: var(--font-weight-bold);
    height: 0.875rem;
    line-height: 1;
    place-items: center;
    width: 0.875rem;
  }

  .member-heading {
    align-items: center;
    display: flex;
    gap: var(--space-150);
    min-width: 0;
  }

  .member-role {
    background: var(--primary-container);
    border-radius: var(--radius-pill);
    color: var(--primary-on-container);
    flex: none;
    font-size: var(--font-size-small);
    max-width: 48%;
    overflow: hidden;
    padding: 0 var(--space-150);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .matrix-id {
    color: var(--surface-var-on-container);
    font-size: var(--font-size-small);
    line-height: var(--line-height-small);
    overflow-wrap: anywhere;
  }

  .id-only :global(.member-name) {
    max-width: none;
    overflow-wrap: anywhere;
    white-space: normal;
  }

  .member-identity-main {
    align-items: center;
    display: flex;
    flex: 1;
    gap: var(--space-200);
    min-width: 0;
  }

  .member-identity-text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .member-identity-status {
    color: var(--surface-var-on-container);
    font-size: var(--font-size-small);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .member-identity-status-emoji {
    margin-inline-end: var(--space-050);
  }

  .member-identity-trailing {
    align-items: center;
    color: var(--surface-var-on-container);
    display: inline-flex;
    flex: none;
    font-size: var(--font-size-small);
    gap: var(--space-200);
    margin-inline-start: auto;
  }
</style>

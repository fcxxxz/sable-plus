// @vitest-environment happy-dom

import { render, screen, within } from '@testing-library/svelte';
import { userEvent } from '@testing-library/user-event';
import { tick, type ComponentProps } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';
import { afterEach, expect, test, vi } from 'vitest';
import type { MemberView } from '#src/generated/protocol';
import { core } from '#lib/core/__mocks__/context.js';
import { copyText } from '#lib/platform/clipboard.js';
import { memberView } from '#lib/test-support/room-views.js';
import TooltipProvider from '#lib/ui/primitives/TooltipProvider.svelte';

vi.mock('#lib/core/context.js');
vi.mock('#lib/platform/clipboard.js', () => ({ copyText: vi.fn() }));

const offline = new SvelteSet<string>();
const unknown = new SvelteSet<string>();
const getPresence = vi.fn((_userId: string) => null);

vi.mock('#lib/rooms/room-list.svelte.js', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useRoomList: () => ({ rooms: [] }),
}));

vi.mock('#lib/rooms/presence.svelte.js', async () => {
  const actual = await vi.importActual<typeof import('#lib/rooms/presence.svelte.js')>(
    '#lib/rooms/presence.svelte.js'
  );
  return {
    ...actual,
    usePresenceStore: () => ({
      get: getPresence,
      peek: (userId: string) =>
        unknown.has(userId)
          ? null
          : {
              presence: offline.has(userId) ? 'offline' : 'online',
              statusMessage: null,
              lastActiveAgo: null,
              receivedAt: 0,
            },
    }),
  };
});

import { preferences, setPreference } from '#lib/settings/preferences.svelte.js';
import {
  contrastRatio,
  roleColorOnDark,
  roleColorOnLight,
} from '#lib/ui/primitives/readable-color.js';

import MembersDrawer from './MembersDrawer.svelte';
import MembersDrawerHarness from './MembersDrawerHarness.test.svelte';
import { MemberListState } from './member-list-state.svelte.js';
import { MAX_PRESENCE_BATCH } from './visible-member-presence.js';
import { FOUNDER_POWER_LEVEL } from '../settings/power-level-tags';

const observerBackup = globalThis.IntersectionObserver;

afterEach(() => {
  core.memberPreviews.clear();
  offline.clear();
  unknown.clear();
  getPresence.mockClear();
  vi.mocked(copyText).mockClear();
  localStorage.clear();
  setPreference('memberSort', 'name-asc');
  setPreference('groupMembersByPresence', true);
  globalThis.IntersectionObserver = observerBackup;
});

const user = userEvent.setup();
const memberNames = () =>
  Array.from(
    document.querySelectorAll('.member-identity-button'),
    (member) => member.querySelector('.member-name')?.textContent
  );
const groups = () =>
  screen.queryAllByRole('heading', { level: 3 }).map((heading) => heading.textContent);
const drawer = () => screen.getByRole('complementary');

function renderDrawer(props: Partial<ComponentProps<typeof MembersDrawer>> = {}) {
  return render(
    MembersDrawer,
    {
      members: [],
      loading: false,
      onMemberProfile: vi.fn(),
      ...props,
    },
    { wrapper: TooltipProvider }
  );
}

function member(name: string, level = 0): MemberView {
  return memberView({
    user_id: `@${name.toLowerCase().replaceAll(' ', '')}:example.org`,
    display_name: name,
    real_name: name,
    power_level: level,
  });
}

async function renderPreview(props: Partial<ComponentProps<typeof MembersDrawer>> = {}) {
  const view = renderDrawer({ roomId: '!room:test', members: [member('Amy')], ...props });
  await tick();
  await view.rerender({ members: [], loading: true });
  return view;
}

test('shows a room preview while members and roles reload', async () => {
  const props = {
    roomId: '!first:test',
    members: Array.from({ length: 60 }, (_, i) => member(`User ${i}`, 50)),
    powerTags: { 50: { name: 'Helpers', color: '#ff0000', icon: null } },
    onMemberProfile: vi.fn(),
  };
  const { rerender } = await renderPreview(props);
  const initial = memberNames();
  expect(initial).toHaveLength(30);

  const pending = { ...props, loading: true, members: [], powerTags: null };
  await rerender({ ...pending, roomId: '!second:test' });
  expect(memberNames()).toEqual([]);
  expect(screen.getByText(/Loading members/)).toBeInTheDocument();

  await rerender(pending);
  expect(memberNames()).toEqual(initial);
  expect(groups()).toEqual(['Helpers']);
  expect(screen.getByText('60 members')).toBeInTheDocument();
  expect(screen.queryByText(/Loading members/)).not.toBeInTheDocument();
  expect(document.querySelector('.load-sentinel')).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'User 0' }));
  expect(props.onMemberProfile).toHaveBeenCalledWith('@user0:example.org', expect.any(HTMLElement));

  await rerender({ ...props, loading: false, members: [member('Renamed', 50)] });
  expect(memberNames()).toEqual(['Renamed']);
  expect(screen.getByText('1 member')).toBeInTheDocument();
});

test('desktop footer reports search results and filters separately from the room total', async () => {
  const loadMembership = vi.fn(() =>
    Promise.resolve([{ ...member('Bob'), membership: 'leave' as const }])
  );
  renderDrawer({ members: [member('Amy'), member('Bob')], loadMembership });
  await tick();

  const search = screen.getByRole('textbox', { name: 'Search members' });
  await user.type(search, 'Amy');
  expect(screen.getByText('2 members')).toBeInTheDocument();
  expect(await screen.findByText('1 result')).toBeInTheDocument();

  await user.clear(search);
  expect(screen.queryByText('1 result')).not.toBeInTheDocument();

  await user.click(screen.getByRole('button', { name: 'Filter members: Joined' }));
  await user.click(screen.getByRole('menuitemradio', { name: /Left/ }));

  expect(await screen.findByText('Left · 1')).toBeInTheDocument();
  expect(screen.getByText('2 members')).toBeInTheDocument();
});

test('waits for full data when searching or filtering a preview', async () => {
  const props = {
    loadMembership: vi.fn(() =>
      Promise.resolve([{ ...member('Bob'), membership: 'leave' as const }])
    ),
  };
  await renderPreview(props);
  expect(memberNames()).toEqual(['Amy']);

  const search = screen.getByRole('textbox', { name: 'Search members' });
  await user.type(search, 'Bob');
  expect(memberNames()).toEqual([]);
  expect(screen.getByText(/Loading members/)).toBeInTheDocument();
  await user.clear(search);
  expect(memberNames()).toEqual(['Amy']);

  await user.click(screen.getByRole('button', { name: 'Filter members: Joined' }));
  await user.click(screen.getByRole('menuitemradio', { name: /Left/ }));
  expect(memberNames()).toEqual(['Bob']);
  expect(props.loadMembership).toHaveBeenCalledWith('leave');
});

test('drops a displayed preview when the account cache clears', async () => {
  await renderPreview();
  expect(memberNames()).toEqual(['Amy']);
  core.memberPreviews.clear();
  await tick();
  expect(memberNames()).toEqual([]);
  expect(screen.getByText(/Loading members/)).toBeInTheDocument();
});

test('skips previews after sort or grouping changes', async () => {
  const { rerender } = await renderPreview();
  expect(memberNames()).toEqual(['Amy']);
  setPreference('memberSort', 'name-desc');
  await tick();
  expect(memberNames()).toEqual([]);
  setPreference('memberSort', 'name-asc');
  await tick();
  expect(memberNames()).toEqual(['Amy']);
  setPreference('groupMembersByPresence', false);
  await tick();
  expect(memberNames()).toEqual([]);
  setPreference('groupMembersByPresence', true);
  await rerender({ alwaysListedFrom: 50 });
  expect(memberNames()).toEqual([]);
});

test('ignores old filter responses after switching rooms', async () => {
  const replies: ((members: MemberView[]) => void)[] = [];
  const loadMembership = vi.fn(() => new Promise<MemberView[]>((resolve) => replies.push(resolve)));
  const { rerender } = renderDrawer({ roomId: '!first:test', members: [], loadMembership });
  await user.click(screen.getByRole('button', { name: 'Filter members: Joined' }));
  await user.click(screen.getByRole('menuitemradio', { name: /Left/ }));
  await rerender({ roomId: '!second:test' });
  expect(loadMembership).toHaveBeenCalledTimes(2);
  replies[1]([{ ...member('Bob'), membership: 'leave' }]);
  await tick();
  expect(memberNames()).toEqual(['Bob']);
  replies[0]([{ ...member('Amy'), membership: 'leave' }]);
  await tick();
  expect(memberNames()).toEqual(['Bob']);
});

test('sorts members by power then name and opens their profile', async () => {
  const onMemberProfile = vi.fn();
  renderDrawer({
    members: [member('Zoe'), member('Bob', 100), member('Amy', 100)],
    onMemberProfile,
  });
  await tick();

  expect(memberNames()).toEqual(['Amy', 'Bob', 'Zoe']);
  const amy = screen.getByRole('button', { name: 'Amy' });
  await user.click(amy);
  expect(onMemberProfile).toHaveBeenCalledWith('@amy:example.org', amy);
  setPreference('memberSort', 'name-desc');
  await tick();
  expect(memberNames()).toEqual(['Bob', 'Amy', 'Zoe']);
});

test.each([
  { level: 50, name: 'Sentinel', icon: '🛡️' },
  { level: FOUNDER_POWER_LEVEL, name: 'Founder', icon: '👑' },
])('shows saved $name flair in the member list', async ({ level, name, icon }) => {
  renderDrawer({
    members: [member('Amy', level)],
    powerTags: { [level]: { name, color: '#ff0000', icon } },
  });
  await tick();

  expect(groups()).toEqual([`${icon}${name}`]);
  expect(document.querySelector('.member-identity-row .role-tag-icon')).not.toBeInTheDocument();
  expect(screen.getByText('Amy')).toHaveAttribute('style', expect.stringContaining('#cf0000'));
});

test('tints a role heading with its colour corrected for each theme', async () => {
  renderDrawer({ members: [member('Amy', FOUNDER_POWER_LEVEL)], powerTags: {} });
  await tick();

  const heading = screen.getByRole('heading', { level: 3 });
  expect(heading).toHaveClass('tinted');
  expect(heading.style.getPropertyValue('--name-color-on-light')).toBe(roleColorOnLight('#0000ff'));
  expect(heading.style.getPropertyValue('--name-color-on-dark')).toBe(roleColorOnDark('#0000ff'));
});

test('keeps a role heading legible when the name colour correction is off', async () => {
  const before = preferences.nameColorCorrection;
  try {
    preferences.nameColorCorrection = 'off';
    renderDrawer({ members: [member('Amy', FOUNDER_POWER_LEVEL)], powerTags: {} });
    await tick();

    const heading = screen.getByRole('heading', { level: 3 });
    const light = heading.style.getPropertyValue('--name-color-on-light');
    const dark = heading.style.getPropertyValue('--name-color-on-dark');
    expect(contrastRatio(light, '#e4e4e7')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio(dark, '#2d2c36')).toBeGreaterThanOrEqual(4.5);
  } finally {
    preferences.nameColorCorrection = before;
  }
});

test('waits for room role tags instead of briefly rendering default labels', async () => {
  renderDrawer({ members: [member('Amy', 50)], powerTags: null });
  await tick();

  expect(screen.getByText(/Loading members/)).toBeInTheDocument();
  expect(groups()).toEqual([]);
});

test('remembers the width after resizing with the keyboard', async () => {
  const first = renderDrawer();
  await tick();
  screen.getByRole('slider').focus();
  await user.keyboard('{ArrowLeft}');
  expect(drawer().style.width).toBe('282px');
  first.unmount();

  renderDrawer();
  await tick();

  expect(drawer().style.width).toBe('282px');
});

test('the measured conversation initializes the drawer and its slider in pixels', async () => {
  const root = document.documentElement;
  const before = root.style.fontSize;
  root.style.fontSize = '16px';
  try {
    const { rerender } = render(
      MembersDrawerHarness,
      { roomRem: 926 / 16 },
      { wrapper: TooltipProvider }
    );
    const slider = screen.getByRole('slider');
    expect(drawer().style.width).toBe('425px');
    expect(slider).toHaveAttribute('aria-valuenow', '425');
    expect(slider).toHaveAttribute('aria-valuemax', '537');
    await rerender({ roomRem: 36 });
    expect(slider).toHaveAttribute('aria-valuemin', '224');
    expect(slider).toHaveAttribute('aria-valuemax', '256');
    expect(drawer().style.width).toBe('256px');
    slider.focus();
    await user.keyboard('{ArrowRight}');
    expect(drawer().style.width).toBe('240px');
  } finally {
    root.style.fontSize = before;
  }
});

test('a membership tab loads again when the room members change', async () => {
  const loadMembership = vi.fn(() => Promise.resolve([]));
  const { rerender } = renderDrawer({ members: [], loadMembership });
  expect(loadMembership).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Filter members: Joined' }));
  await user.click(screen.getByRole('menuitemradio', { name: /Left/ }));
  await tick();
  expect(loadMembership).toHaveBeenCalledTimes(1);

  await rerender({ members: [] });
  await tick();
  expect(loadMembership).toHaveBeenCalledTimes(2);
});

test('renders a first page of members and grows when the sentinel shows', async () => {
  const observers: IntersectionObserverCallback[] = [];
  globalThis.IntersectionObserver = class {
    disconnect = vi.fn();
    observe = vi.fn();
    constructor(callback: IntersectionObserverCallback) {
      observers.push(callback);
    }
  } as unknown as typeof IntersectionObserver;

  const members = Array.from({ length: 40 }, (_, index) => member(`User ${index}`));
  renderDrawer({ members });
  await tick();

  expect(memberNames()).toHaveLength(30);
  expect(document.querySelector('.load-sentinel')).toBeInTheDocument();

  observers[0]([{ isIntersecting: true }] as IntersectionObserverEntry[], {} as never);
  await tick();

  expect(memberNames()).toHaveLength(40);
  expect(document.querySelector('.load-sentinel')).not.toBeInTheDocument();
});

test('groups confirmed offline members and drops service members', async () => {
  offline.add('@zoe:example.org');
  offline.add('@amy:example.org');
  renderDrawer({
    members: [member('Zoe', 100), member('Amy'), { ...member('Bot', 100), service: true }],
  });
  await tick();

  expect(memberNames()).toEqual(['Zoe', 'Amy']);
  expect(groups()).toEqual(['Admin', 'Offline']);
  expect(screen.getByText('2 members')).toBeInTheDocument();
});

test('missing presence keeps a member in the role group without inferring offline', async () => {
  unknown.add('@amy:example.org');
  offline.add('@bob:example.org');
  renderDrawer({ members: [member('Amy'), member('Bob'), member('Zoe')] });
  await tick();
  expect(groups()).toEqual(['Member', 'Offline']);
  const amy = screen.getByRole('button', { name: 'Amy' });
  expect(amy.querySelector('[data-presence]')).toBeNull();
  expect(amy).toHaveAccessibleDescription(/Presence unknown/);
  expect(
    screen.getByRole('button', { name: 'Bob' }).querySelector('[data-presence="offline"]')
  ).toBeTruthy();
  expect(
    screen.getByRole('button', { name: 'Zoe' }).querySelector('[data-presence="online"]')
  ).toBeTruthy();
});

function observeVisibility() {
  const observers = new Map<Element, IntersectionObserverCallback>();
  globalThis.IntersectionObserver = class {
    constructor(private readonly callback: IntersectionObserverCallback) {}
    disconnect = vi.fn();
    observe(node: Element) {
      observers.set(node, this.callback);
    }
    unobserve(node: Element) {
      observers.delete(node);
    }
  } as unknown as typeof IntersectionObserver;
  return (rows: Element[], isIntersecting = true) => {
    const observe = observers.get(rows[0]);
    if (!observe) throw new Error('Missing row observer');
    observe(
      rows.map((target) => ({ target, isIntersecting })) as IntersectionObserverEntry[],
      {} as never
    );
  };
}

test('requests uncached presence when a joined row first becomes visible', async () => {
  const visible = observeVisibility();
  unknown.add('@amy:example.org');
  unknown.add('@bob:example.org');
  renderDrawer({ members: [member('Amy'), member('Bob'), member('Zoe')] });
  await tick();
  expect(getPresence).not.toHaveBeenCalled();
  const row = screen.getByRole('button', { name: 'Amy' }).closest('li');
  if (!row) throw new Error('Missing member row');
  visible([row], false);
  expect(getPresence).not.toHaveBeenCalled();
  visible([row]);
  visible([row]);
  expect(getPresence).toHaveBeenCalledExactlyOnceWith('@amy:example.org');
});

test('offline replies and scroll anchoring never refill the visible presence batch', async () => {
  const visible = observeVisibility();
  const members = Array.from({ length: 200 }, (_, index) =>
    member(`User ${String(index).padStart(3, '0')}`)
  );
  for (const user of members) unknown.add(user.user_id);
  renderDrawer({ members });
  await tick();
  const viewport = document.querySelector('.panel-body');
  if (!viewport) throw new Error('Missing members viewport');
  const firstRows = () => [...document.querySelectorAll('.member-groups li')].slice(0, 5);
  visible(firstRows());
  expect(getPresence).toHaveBeenCalledTimes(5);

  // Every result moves one user to the offline group, exposing a fresh unknown one.
  const replyOffline = async (start: number) => {
    for (const [id] of getPresence.mock.calls.slice(start)) {
      offline.add(id);
      unknown.delete(id);
      await tick();
      viewport.scrollTop += 48;
      viewport.dispatchEvent(new Event('scroll'));
      visible(firstRows());
    }
  };
  await replyOffline(0);
  expect(memberNames()[0]).toBe('User 005');
  expect(getPresence).toHaveBeenCalledTimes(5);

  viewport.dispatchEvent(new WheelEvent('wheel', { deltaY: 120 }));
  viewport.scrollTop += 120;
  viewport.dispatchEvent(new Event('scroll'));
  await vi.waitFor(() => expect(getPresence).toHaveBeenCalledTimes(10));
  await replyOffline(5);
  expect(getPresence).toHaveBeenCalledTimes(10);

  await user.type(screen.getByRole('textbox', { name: 'Search members' }), 'User 195');
  visible(firstRows());
  expect(getPresence).toHaveBeenCalledTimes(11);
  expect(getPresence).toHaveBeenLastCalledWith('@user195:example.org');
});

test('even an oversized viewport never queries more than a single bounded batch', async () => {
  const visible = observeVisibility();
  const members = Array.from({ length: 200 }, (_, index) => member(`User ${index}`));
  for (const user of members) unknown.add(user.user_id);
  renderDrawer({ members });
  await tick();
  const rows = [...document.querySelectorAll('.member-groups li')];
  expect(rows.length).toBeGreaterThan(MAX_PRESENCE_BATCH);
  visible(rows);
  visible(rows);
  expect(getPresence).toHaveBeenCalledTimes(MAX_PRESENCE_BATCH);
});

test('keeps the room-defined zero-level role on an offline member', async () => {
  offline.add('@amy:example.org');
  renderDrawer({
    members: [member('Amy')],
    powerTags: { 0: { name: 'Contributor', icon: null, color: null } },
  });
  await tick();
  expect(groups()).toEqual(['Offline']);
  expect(
    within(screen.getByRole('button', { name: 'Amy' })).getByText('Contributor')
  ).toBeInTheDocument();
});

test('the compact room details and wide drawer share the query and Matrix ID preference', async () => {
  const view = new MemberListState();
  const props = { view, members: [member('Amy'), member('Bob')] };
  const wide = renderDrawer(props);
  await user.type(screen.getByRole('textbox', { name: 'Search members' }), 'Amy');
  await user.click(screen.getByRole('button', { name: 'Matrix ID' }));
  wide.unmount();
  const compact = renderDrawer({ ...props, compact: true });
  expect(memberNames()).toEqual(['Amy']);
  expect(document.querySelector('.matrix-id')).toBeNull();
  expect(new MemberListState().showMatrixId).toBe(false);
  await user.click(screen.getByRole('button', { name: 'Matrix ID' }));
  compact.unmount();
  renderDrawer(props);
  expect(document.querySelector('.matrix-id')).toHaveTextContent('@amy:example.org');
});

test('disambiguates duplicate names by MXID and copies the chosen account without opening its profile', async () => {
  const onMemberProfile = vi.fn();
  const id = '@alex:another.example';
  renderDrawer({
    members: [member('Alex'), { ...member('Alex', 100), user_id: id }],
    onMemberProfile,
  });
  await user.type(screen.getByRole('textbox', { name: 'Search members' }), 'another.EXAMPLE');
  const row = screen.getByRole('button', { name: 'Alex' });
  expect(within(row).getByText(id)).toBeInTheDocument();
  expect(within(row).getByText('Admin')).toBeInTheDocument();
  const copy = screen.getByRole('button', { name: 'Copy Matrix ID' });
  expect(copy).toHaveAccessibleDescription(id);
  await user.click(copy);
  expect(copyText).toHaveBeenCalledWith(id);
  expect(onMemberProfile).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Matrix ID' }));
  expect(within(row).queryByText(id)).toBeNull();
  expect(row).toHaveAccessibleDescription(/@alex:another.example/);
  await user.click(row);
  expect(onMemberProfile).toHaveBeenCalledWith(id, row);
});

test('only offers invite with a callback and lets a keyboard user close the panel', async () => {
  const onClose = vi.fn();
  const onInvite = vi.fn();
  const { rerender } = renderDrawer({ onClose });
  expect(screen.queryByRole('button', { name: 'Invite' })).toBeNull();
  await rerender({ onInvite });
  await user.click(screen.getByRole('button', { name: 'Invite' }));
  expect(onInvite).toHaveBeenCalledOnce();
  screen.getByRole('textbox', { name: 'Search members' }).focus();
  await user.keyboard('{Escape}');
  expect(onClose).toHaveBeenCalledOnce();
});

test('keeps power-level groups when presence grouping is off', async () => {
  setPreference('groupMembersByPresence', false);
  offline.add('@zoe:example.org');
  renderDrawer({ members: [member('Zoe', 100), member('Amy')] });
  await tick();

  expect(groups()).toEqual(['Admin', 'Member']);
});

test('Pylon rooms split owners and admins without changing Matrix power', async () => {
  const members = [member('Alice', 75), member('Bob', 50), member('Eve', 0)];
  renderDrawer({ bridgeNetwork: 'Matrix Pylon', members });
  await tick();
  expect(screen.getByRole('heading', { name: 'Group owner' })).toBeInTheDocument();
  expect(screen.getByRole('heading', { name: 'Admin' })).toBeInTheDocument();
  expect(members.map((m) => m.power_level)).toEqual([75, 50, 0]);
});

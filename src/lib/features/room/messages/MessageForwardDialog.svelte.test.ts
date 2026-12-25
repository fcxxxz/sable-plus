// @vitest-environment happy-dom
import { render, screen } from '@testing-library/svelte';
import { userEvent } from '@testing-library/user-event';
import { test, expect, vi } from 'vitest';
import { roomView } from '#lib/test-support/room-views.js';
import type { RoomListItemView } from '#src/generated/protocol';
const rooms = vi.hoisted(() => [] as RoomListItemView[]);
vi.mock('#lib/rooms/room-list.svelte.js', () => ({
  useRoomList: () => ({
    rooms,
    byId: (id: string) => rooms.find((r) => r.room_id === id),
    roomSpaces: () => null,
  }),
}));
import MessageForwardDialog from './MessageForwardDialog.svelte';

test('an encrypted source requires a fresh confirmation for each target set', async () => {
  const user = userEvent.setup();
  const onForward = vi.fn();
  rooms.push(
    ...[true, false, null, true].map((encrypted, i) =>
      roomView({
        room_id: '!r' + i + ':test',
        name: 'Room ' + i,
        display_name: 'Room ' + i,
        encrypted,
        direct_targets: ['@user' + i + ':test'],
      })
    )
  );
  render(MessageForwardDialog, { open: true, roomId: '!r0:test', preview: 'Private', onForward });
  const search = await screen.findByRole('textbox');
  await user.type(search, '@USER1');
  await user.click(screen.getByRole('checkbox', { name: /Room 1/ }));
  const confirm = screen.getByLabelText('Forward anyway');
  const send = screen.getByRole('button', { name: 'Forward' });
  expect(send).toBeDisabled();
  await user.click(confirm);
  expect(send).toBeEnabled();
  await user.clear(search);
  await user.click(screen.getByRole('checkbox', { name: /Room 2/ }));
  expect(send).toBeDisabled();
  expect(onForward).not.toHaveBeenCalled();
  await user.click(screen.getByRole('checkbox', { name: /Room 2/ }));
  expect(send).toBeDisabled();
  await user.click(screen.getByRole('checkbox', { name: /Room 2/ }));
  await user.click(screen.getByLabelText('Forward anyway'));
  await user.click(send);
  expect(onForward).toHaveBeenCalledWith(['!r1:test', '!r2:test'], true);
});

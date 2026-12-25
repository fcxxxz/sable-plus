import { createContext } from 'svelte';
import { clamp } from '#lib/clamp.js';
import { readText, writeText } from '#lib/platform/local-json.js';

// Measure the conversation after the room switcher and navigation have taken their space.
const [getRoomSize, provideRoomSize, hasRoomSize] =
  createContext<() => { roomRem: number; threeColumns: boolean }>();
export { provideRoomSize };

export function panelBounds(roomRem: number, min: number, max: number, threeColumns = false) {
  // Match RoomView's grid. At the 36rem breakpoint keep 2rem of travel for the handle.
  const available = threeColumns ? (roomRem - 20) / 2 : Math.min(roomRem * 0.58, roomRem - 20);
  const limit = clamp(available, 14, max);
  const minimum = clamp(min, 14, limit - 2);
  const preferred = clamp(threeColumns ? roomRem / 3 : roomRem * 0.46, minimum, limit);
  return { preferred, limit, minimum };
}

export function roomPanelSize(
  key: string,
  unit: 'px' | 'rem',
  fallback: number,
  min: number,
  max: number
) {
  const roomSize = hasRoomSize() ? getRoomSize() : null;
  const stored = Number.parseFloat(readText(key) ?? '');
  let chosen = $state<number | null>(Number.isFinite(stored) ? stored : null);
  const bounds = $derived.by(() => {
    const room = roomSize?.();
    if (!room || room.roomRem < 36) return { preferred: fallback, limit: max, minimum: min };
    // Existing member widths are saved in pixels. Other panels store rem.
    const scale =
      unit === 'px' ? Number.parseFloat(getComputedStyle(document.documentElement).fontSize) : 1;
    const { preferred, limit, minimum } = panelBounds(
      room.roomRem,
      min / scale,
      max / scale,
      room.threeColumns
    );
    const convert = (value: number) => (unit === 'px' ? Math.floor(value * scale) : value);
    return {
      preferred: convert(preferred),
      limit: convert(limit),
      minimum: unit === 'px' ? Math.ceil(minimum * scale) : minimum,
    };
  });

  return {
    get min() {
      return bounds.minimum;
    },
    get max() {
      return bounds.limit;
    },
    get width() {
      return clamp(chosen ?? bounds.preferred, bounds.minimum, bounds.limit);
    },
    resize(next: number) {
      chosen = clamp(next, bounds.minimum, bounds.limit);
    },
    commit() {
      if (chosen !== null) writeText(key, String(chosen));
    },
  };
}

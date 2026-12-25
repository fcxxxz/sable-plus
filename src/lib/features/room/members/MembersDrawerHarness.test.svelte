<script lang="ts">
  import { provideRoomSize } from '../room-panel-size.svelte.js';
  import MembersDrawer from './MembersDrawer.svelte';

  let { roomRem }: { roomRem: number } = $props();
  provideRoomSize(() => ({ roomRem, threeColumns: false }));
</script>

<MembersDrawer members={[]} loading={false} onMemberProfile={() => {}} />

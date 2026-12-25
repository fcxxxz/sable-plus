import { readText, writeText } from '#lib/platform/local-json.js';
import type { MembershipFilter } from '#lib/rooms/member-listing.js';

const matrixIdKey = 'sable-members-show-matrix-id';

/** The drawer can change containers while the user is filtering members. */
export class MemberListState {
  search = $state('');
  filter = $state<MembershipFilter>('join');
  showMatrixId = $state(readText(matrixIdKey) !== 'false');

  toggleMatrixId(): void {
    this.showMatrixId = !this.showMatrixId;
    writeText(matrixIdKey, String(this.showMatrixId));
  }

  resetFilter(): void {
    this.search = '';
    this.filter = 'join';
  }
}

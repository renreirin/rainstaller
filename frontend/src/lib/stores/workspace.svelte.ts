export type WorkspaceView = 'game' | 'settings';
export type ModFilter = 'all' | 'installed' | 'updates';

export class WorkspaceStore {
  view = $state<WorkspaceView>('game');
  selectedGameId = $state<string | null>(null);
  filter = $state<ModFilter>('all');
  searchQuery = $state('');
  drawerModId = $state<string | null>(null);

  selectGame(gameId: string): void {
    if (this.selectedGameId !== gameId) {
      this.drawerModId = null;
    }
    this.selectedGameId = gameId;
    this.view = 'game';
  }

  openSettings(): void {
    this.view = 'settings';
    this.drawerModId = null;
  }

  setFilter(filter: ModFilter): void {
    this.filter = filter;
  }

  setSearchQuery(query: string): void {
    this.searchQuery = query;
  }

  openDrawer(modId: string): void {
    this.drawerModId = modId;
  }

  closeDrawer(): void {
    this.drawerModId = null;
  }

  reset(): void {
    this.view = 'game';
    this.selectedGameId = null;
    this.filter = 'all';
    this.searchQuery = '';
    this.drawerModId = null;
  }
}

export const workspaceStore = new WorkspaceStore();

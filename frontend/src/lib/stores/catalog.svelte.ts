import { api, parseAppError, subscribeEvent } from '../api/bridge';
import type { Catalog, CatalogMeta, CatalogSource } from '../types/models';

export class CatalogStore {
  catalog = $state<Catalog | null>(null);
  source = $state<CatalogSource>('none');
  meta = $state<CatalogMeta | null>(null);
  loading = $state(false);
  offlineError = $state<string | null>(null);
  schemaError = $state<string | null>(null);
  error = $state<string | null>(null);

  private unsub: (() => void) | null = null;

  init(): () => void {
    this.dispose();
    this.unsub = subscribeEvent('catalog:source', (source) => {
      this.source = source;
    });
    return () => this.dispose();
  }

  async load(force = false): Promise<void> {
    this.loading = true;
    this.error = null;
    this.schemaError = null;
    try {
      const res = await api.fetchCatalog(force);
      if (res.catalog) {
        this.catalog = res.catalog;
        this.source = res.source;
      } else if (res.source === 'none') {
        this.catalog = null;
        this.source = 'none';
      } else if (!this.catalog) {
        this.source = res.source;
      }

      if (res.source === 'remote') {
        this.offlineError = null;
      } else {
        this.offlineError = res.offlineError ?? null;
      }
    } catch (err) {
      const appErr = parseAppError(err);
      this.error = appErr.message;
      if (appErr.code === 'ERR_SCHEMA_UNSUPPORTED') {
        this.schemaError = appErr.message;
      } else {
        this.offlineError = appErr.message;
      }
    } finally {
      this.loading = false;
    }
  }

  async loadMeta(): Promise<void> {
    try {
      this.meta = await api.getCatalogMeta();
    } catch (err) {
      this.error = parseAppError(err).message;
    }
  }

  dispose(): void {
    this.unsub?.();
    this.unsub = null;
  }

  reset(): void {
    this.dispose();
    this.catalog = null;
    this.source = 'none';
    this.meta = null;
    this.loading = false;
    this.offlineError = null;
    this.schemaError = null;
    this.error = null;
  }
}

export const catalogStore = new CatalogStore();

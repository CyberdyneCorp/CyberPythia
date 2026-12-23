/** A list that the API serves in pages. Loads them one after another, so that filters see it all. */
import type { Page } from '$lib/models';

/** Pages loaded without asking: 1,000 entries. More would run into the API's rate limit. */
const AUTOMATIC_PAGES = 10;

export class PagedList<T> {
  items = $state<T[]>([]);
  loading = $state(false);
  /** The next page to ask for; null when everything is here. */
  next = $state<number | null>(1);

  constructor(private fetchPage: (page: number) => Promise<Page<T>>) {}

  async load(): Promise<void> {
    if (this.loading || this.next === null) return;
    this.loading = true;
    try {
      for (let count = 0; count < AUTOMATIC_PAGES && this.next !== null; count++) {
        const page: Page<T> = await this.fetchPage(this.next);
        this.items = [...this.items, ...page.items];
        this.next = page.next_page;
      }
    } finally {
      this.loading = false;
    }
  }
}

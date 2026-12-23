# Redesign the web app

## Why

The web app grew one panel at a time. Repository cards waste space, issue, pull request, document and
file lists silently stop at 100 entries, answers and OpenSpec changes appear as raw Markdown, search
results lead only to a repository, the settings are one page of over 3,000 px, and on a phone every
page is wider than the screen. Some actions that remove data run without asking.

## What Changes

- Repositories are a sortable table with health, sync state and views (indexed, failed, not indexed),
  and bulk actions on ticked rows.
- The repository page always shows name, mode, sync state and a sync button. Nine tabs instead of
  eleven: Capabilities and Metrics are part of the Overview, which gains a chart of open issues.
  The open tab, document and folder are part of the address.
- Lists load completely, and issues and pull requests can be filtered. Files are browsed by folder.
- Intelligence shows key figures and one sortable table with health and delivery.
- Searches are part of the address and lead to the document, issue or code line.
- Quick search (⌘K or Ctrl+K) opens a repository or starts a search from any page.
- Settings have sections and are hidden from people who may not change them.
- Un-indexing, revoking a key and deleting a memory ask first.
- A sync that ends only partly no longer counts as running for ever.

## Capabilities

### Modified Capabilities

- `web-ui`: the behavior above.

## Impact

Only `mnemosyne-web`. The API, the database and the MCP tools stay as they are, and old links work.

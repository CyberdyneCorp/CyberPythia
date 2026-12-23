## ADDED Requirements

### Requirement: Quick search
Every page SHALL offer a quick search, also opened with ⌘K or Ctrl+K, that finds indexed repositories by name and starts a search in docs, code or issues. It SHALL be usable with the keyboard alone.

#### Scenario: Jump to a repository
- **WHEN** a user presses ⌘K, types part of a repository name and presses Enter
- **THEN** that repository's page SHALL open

### Requirement: Addresses show the same view again
The address SHALL contain the open tab, document and folder of a repository, the text, kind and organization of a search, the organization on the Intelligence page, and the section of the settings. Addresses of the former Capabilities and Metrics tabs SHALL open the Overview.

#### Scenario: Shared link to a document
- **WHEN** a user opens a link to a repository's document
- **THEN** the Docs tab SHALL show that document

#### Scenario: Link to a former tab
- **WHEN** a user opens a repository with `?tab=metrics`
- **THEN** the Overview SHALL be shown, with the metrics

### Requirement: Complete lists
Docs, issues, pull requests and files SHALL be loaded beyond the first page of the API. When a list stops before the end, the UI SHALL say so and offer to load more.

#### Scenario: More than one page of issues
- **GIVEN** a repository with 140 issues
- **WHEN** a user opens the Issues tab
- **THEN** filters and counts SHALL cover all 140

### Requirement: Confirmation before removal
The UI SHALL ask for confirmation, naming what is affected, before it stops indexing repositories, revokes an API key or deletes a memory.

#### Scenario: Cancel un-indexing
- **WHEN** an admin chooses to stop indexing a repository and then cancels
- **THEN** the repository SHALL stay indexed in its previous mode

### Requirement: Small screens
Pages SHALL NOT be wider than the screen at 390 px; wide tables SHALL scroll or leave out secondary columns.

#### Scenario: Repositories on a phone
- **WHEN** a user opens the repository list at 390 px
- **THEN** name, health and sync state SHALL be visible without scrolling sideways

## MODIFIED Requirements

### Requirement: Repository dashboard
The UI SHALL show discovered repositories as a table with name, description, language, health grade, indexed content and sync state. It SHALL offer views for indexed, failed, not indexed and all repositories with their counts, and sorting by name, last sync and health. Admins SHALL be able to enable/disable indexing, set the indexing mode, and trigger sync from the table, with visible sync progress.

#### Scenario: Sync progress
- **WHEN** an admin triggers a sync
- **THEN** the row SHALL show live sync status until the job succeeds, partly succeeds or fails

#### Scenario: Find failed syncs
- **WHEN** a user chooses the view of failed syncs
- **THEN** only repositories whose latest sync failed SHALL be shown

### Requirement: Repository detail
The repository page SHALL always show name, description, language, indexed content, sync state and a link to GitHub, and to admins a sync action. It SHALL have the tabs Overview (key figures, health, delivery, capabilities), Ask (answers and context packs), Code search, Docs (list and rendered document side by side), OpenSpec (changes with proposal, design and tasks), Issues and Pull requests (filtered by text, state and label), Files (by folder, when captured) and Memory.

#### Scenario: Documentation tab
- **WHEN** a user opens the Docs tab of a synced repository
- **THEN** its documents SHALL be listed and the README, if any, SHALL be shown as formatted markdown

#### Scenario: Filter issues
- **WHEN** a user chooses a state or label, or types part of a title, number or author
- **THEN** only matching issues SHALL be shown, each linking to GitHub

### Requirement: Intelligence dashboard
The web UI SHALL provide an Intelligence route with key figures and one table of all repositories with health score and grade, typical time to close, late milestones and backlog direction, sortable by column and filtered by name. It SHALL also list the most-active, abandoned and bug-heavy repositories. Repositories without metrics SHALL be shown with an insufficient-data indicator. All list renders SHALL use stable keys.

#### Scenario: Portfolio dashboard loads
- **GIVEN** an authenticated user with the `mnemosyne` entitlement
- **WHEN** they open the Intelligence page
- **THEN** the table and the most-active, abandoned, and bug-heavy groupings SHALL be displayed

#### Scenario: Repository lacking metrics
- **GIVEN** an enabled repository that has not been synced
- **WHEN** the page renders
- **THEN** that repository SHALL show an insufficient-data indicator rather than a fabricated score, and SHALL sort last

### Requirement: Delivery dashboard view
The Intelligence page SHALL show time to close, late milestones and backlog direction per repository. The repository page SHALL show open issues over time as a chart whose values are also available from the keyboard and as a table, with the backlog forecast, work mix and milestones. Charts SHALL be self-contained (no external chart dependency). Metrics lacking data SHALL show an insufficient-data indicator.

#### Scenario: Trend of a repository
- **GIVEN** a repository with at least two daily snapshots
- **WHEN** a user opens its Overview
- **THEN** a chart SHALL show the open issues over time and the exact value of each date on request

#### Scenario: History still collecting
- **GIVEN** a repository without enough snapshots for a trend
- **WHEN** its Overview renders
- **THEN** it SHALL say that there is not enough history instead of showing a fabricated trend

### Requirement: Enable-all / Disable-all on the Repositories dashboard
The repository list SHALL let admins tick repositories, or all repositories currently shown, and index them in a chosen mode or stop indexing them in one action. The shown repositories SHALL be updated in place.

#### Scenario: Enable all filtered repositories
- **GIVEN** the list is filtered to one organization
- **WHEN** the admin ticks all shown and indexes them in a mode
- **THEN** every repository in that filtered view SHALL become enabled in the chosen mode

#### Scenario: Disable all filtered repositories
- **WHEN** the admin ticks all shown, chooses to stop indexing and confirms
- **THEN** every repository in the filtered view SHALL become disabled

### Requirement: Global search page
The web UI SHALL provide a search page (`/search`, linked in the nav) that searches across all indexed repositories by kind (docs, code, issues or repositories) with an optional organization scope. Results SHALL lead to the document, the issue, the code line or the repository that was found; code results SHALL render the matched snippet with its file path and line.

#### Scenario: Search across repositories
- **WHEN** a user enters a query on the search page and picks a kind
- **THEN** the UI SHALL show ranked results across repositories, each linking to what was found

#### Scenario: Code snippet results
- **WHEN** the selected kind is code
- **THEN** each result SHALL show the matched snippet with its `path:line`

### Requirement: Organization-scoped Intelligence view
The Intelligence page SHALL provide an organization filter that scopes the table, the key figures, recent activity and needs-attention lists **server-side**.

#### Scenario: Scoping the Intelligence page
- **WHEN** a user selects an organization in the Intelligence filter
- **THEN** the key figures, table, and activity/stale lists SHALL reflect only that organization

### Requirement: Repository capabilities tab
The Overview of a repository SHALL show its capabilities, bug count, issue/PR counts, and documentation topics, with an action to generate and display a grounded Markdown feature document.

#### Scenario: View capabilities and generate a feature document
- **WHEN** a user opens the Overview and requests a summary
- **THEN** the UI SHALL show the capabilities and render the generated Markdown document

import { expect, test } from '@playwright/test';

/** Phase 5 intelligence dashboard + repository health panel. */
test.use({ storageState: 'e2e/.auth/user.json' });

test.describe('engineering intelligence', () => {
  test('portfolio dashboard scores every repository', async ({ page }) => {
    await page.goto('/intelligence');
    await expect(page.getByRole('heading', { name: 'Engineering Intelligence' })).toBeVisible({
      timeout: 20_000
    });
    await expect(page.getByRole('heading', { name: 'Repositories' })).toBeVisible({
      timeout: 20_000
    });
    // the pilot appears in the table with a grade chip
    const row = page.locator('.score-row', { hasText: 'CyberdyneCorp/CyberPythia' });
    await expect(row.first()).toBeVisible();
    await expect(row.first().locator('.grade-chip')).toBeVisible();
  });

  test('repository detail shows the health panel', async ({ page }) => {
    await page.goto('/repos/02573958-e1bb-4f6a-adc2-4528bab2ceaf');
    await expect(page.getByRole('heading', { name: 'Health', exact: true })).toBeVisible({ timeout: 20_000 });
    // component breakdown renders (documentation is always present once synced)
    await expect(page.getByText('documentation', { exact: true })).toBeVisible();
  });

  test('dashboard shows how long issues take, per repository', async ({ page }) => {
    await page.goto('/intelligence');
    const scorecard = page.locator('section', {
      has: page.getByRole('heading', { name: 'Repositories' })
    });
    await expect(scorecard).toBeVisible({ timeout: 20_000 });
    // 238 repos are capped; use the section filter to locate a pilot
    await scorecard.getByPlaceholder('Filter…').fill('CyberdyneAuth');
    const row = scorecard.locator('tr', { hasText: 'CyberdyneCorp/CyberdyneAuth' });
    // the scorecard aggregates 238 repos, so allow generous load time
    await expect(row.first()).toBeVisible({ timeout: 30_000 });
  });

  test('repository detail shows the delivery panel', async ({ page }) => {
    // CyberdyneAuth has issues/PRs -> flow has data
    await page.goto('/repos/9dc307cb-880f-4edb-a0c3-a910cc419036');
    await expect(page.getByRole('heading', { name: 'Delivery', exact: true })).toBeVisible({ timeout: 20_000 });
    await expect(page.getByRole('heading', { name: 'Time to close an issue' })).toBeVisible({ timeout: 20_000 });
  });
});

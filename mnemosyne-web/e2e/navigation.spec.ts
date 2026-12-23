import { expect, test } from '@playwright/test';

/** What an address shows, and moving between pages. */
test.use({ storageState: 'e2e/.auth/user.json' });

test('a search is part of the address and can be changed', async ({ page }) => {
  await page.goto('/search?q=queue&kind=docs');
  // it once restarted itself for ever and never got past "Searching…"
  await expect(page.getByRole('button', { name: 'Search', exact: true })).toBeEnabled({ timeout: 20_000 });
  await page.getByLabel('Search', { exact: true }).fill('login');
  await expect(page.getByLabel('Search', { exact: true })).toHaveValue('login');
  await page.getByRole('button', { name: 'Issues' }).click();
  await expect(page).toHaveURL(/q=login&kind=issues/);
});

test('quick search opens a repository', async ({ page }) => {
  await page.goto('/');
  await expect(page.locator('.repo').first()).toBeVisible({ timeout: 20_000 });
  await page.keyboard.press('ControlOrMeta+k');
  await page.keyboard.type('CyberdyneAuth');
  await expect(page.getByRole('dialog').getByText('CyberdyneCorp/CyberdyneAuth')).toBeVisible();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'CyberdyneCorp/CyberdyneAuth' })).toBeVisible();
});

test('un-indexing asks first', async ({ page }) => {
  await page.goto('/');
  const row = page.locator('.repo').first();
  await expect(row).toBeVisible({ timeout: 20_000 });
  const mode = row.getByRole('combobox');
  const before = await mode.inputValue();
  await mode.selectOption('off');
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
  await expect(mode).toHaveValue(before);
});

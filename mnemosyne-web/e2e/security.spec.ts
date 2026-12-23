import { expect, test } from '@playwright/test';

test.use({ storageState: 'e2e/.auth/user.json' });

test('every page works within the Content-Security-Policy', async ({ page }) => {
  const problems: string[] = [];
  page.on('pageerror', (error) => problems.push(String(error)));
  page.on('console', (message) => {
    if (/Content Security Policy/i.test(message.text())) problems.push(message.text());
  });

  for (const path of ['/', '/search', '/connections', '/intelligence', '/no/such/page']) {
    const response = await page.goto(path);
    const policy = response?.headers()['content-security-policy'] ?? '';
    const scripts = policy.split(';').find((directive) => directive.includes('script-src'));
    expect(scripts, path).toMatch(/sha256-|nonce-/);
    expect(scripts, path).not.toContain('unsafe-inline');
    await page.waitForLoadState('networkidle');
    await expect(page.locator('body')).not.toBeEmpty();
  }
  expect(problems).toEqual([]);
});

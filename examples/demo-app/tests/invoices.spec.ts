import { test, expect } from '@playwright/test';

test('create an invoice and mark it as paid', async ({ page }) => {
  await test.step('Open the invoices page', async () => {
    await page.goto('/');
    await expect(page.getByRole('heading', { name: 'Invoices' })).toBeVisible();
  });

  await test.step('Start a new invoice', async () => {
    await page.getByRole('button', { name: '+ New invoice' }).click();
    await expect(page.getByRole('dialog')).toBeVisible();
  });

  await test.step('Fill in the customer and the amount', async () => {
    await page.getByLabel('Customer', { exact: true }).fill('Juniper Design Co.');
    await page.getByLabel('Amount (USD)').fill('980');
    await page.getByLabel('Due in').selectOption('30 days');
    await page.getByLabel('Email it to the customer now').check();
  });

  await test.step('Create the invoice', async () => {
    await page.getByRole('button', { name: 'Create invoice' }).click();
    await expect(page.getByRole('status')).toHaveText('INV-1044 created and emailed');
    await expect(page.getByRole('row', { name: /Juniper Design Co\./ })).toContainText('Unpaid');
  });

  await test.step('Mark it as paid', async () => {
    await page.getByRole('button', { name: 'Mark INV-1044 as paid' }).click();
    await expect(page.getByRole('row', { name: /Juniper Design Co\./ })).toContainText('Paid');
  });
});

test('filter to see only unpaid invoices', async ({ page }) => {
  await test.step('Open the invoices page', async () => {
    await page.goto('/');
  });

  await test.step('Show only unpaid invoices', async () => {
    await page.getByRole('tab', { name: 'Unpaid' }).click();
    await expect(page.getByRole('row')).toHaveCount(3);
  });

  await test.step('Search for a customer', async () => {
    await page.getByLabel('Search customer').fill('orbit');
    await expect(page.getByRole('row', { name: /Orbit Labs/ })).toBeVisible();
    await page.getByLabel('Search customer').press('Enter');
  });
});

// SPDX-License-Identifier: MIT OR Apache-2.0

import { connect, expectConnected, expectStatus, openPaired, play, row, select, STOP_PLAYING_HERE, typePairingCode } from './page';
import { expect, test, URL } from './stack';

test('an unpaired browser lands on the settings page, pairs, and stays paired', async ({ page, stack }) => {
  await page.goto(`${URL}/`);
  await expect(page).toHaveURL(`${URL}/settings`);
  await typePairingCode(page, stack);

  await page.goto(`${URL}/`);
  await expectStatus(page, 'Backend connecté');
  await page.reload();
  await expectStatus(page, 'Backend connecté');
  await expect(page).toHaveURL(`${URL}/`);
});

test('the test tone reaches the selected speaker and no other', async ({ page, stack }) => {
  await openPaired(page, stack);
  await connect(page, stack.jbl);
  await connect(page, stack.second);
  await select(page, stack.second);

  expect(await stack.speakersReachedBy(() => play(page))).toEqual([stack.second.name]);
});

test('a lost speaker stops being a target, and is one again when it comes back', async ({ page, stack }) => {
  await openPaired(page, stack);
  await connect(page, stack.jbl);
  await connect(page, stack.second);
  await select(page, stack.jbl);

  const targets = page.getByRole('button', { name: STOP_PLAYING_HERE });
  await stack.jbl.switchOff();
  await expect(targets).toHaveCount(0);
  await expectConnected(page, stack.second);

  await stack.jbl.switchOn();
  // The backend looks for a lost speaker every 15 s. A look that falls while the
  // speaker is off counts as a failure, and the next one waits up to two rounds.
  await expect(row(page, stack.jbl).getByRole('button', { name: STOP_PLAYING_HERE })).toBeVisible({ timeout: 45_000 });
  await expect(targets).toHaveCount(1);
  expect(await stack.speakersReachedBy(() => play(page))).toEqual([stack.jbl.name]);
});

test('the page survives a restart of the backend and reads its configuration again', async ({ page, stack }) => {
  await openPaired(page, stack);

  await stack.stopBackend();
  await expectStatus(page, 'Backend injoignable');

  const configRead = page.waitForResponse(
    (response) => response.url() === `${URL}/api/config` && response.request().method() === 'GET',
  );
  await stack.startBackend({ pairing: false });
  await expectStatus(page, 'Backend connecté');
  // 200: the pairing survived too.
  expect((await configRead).status()).toBe(200);
});

test('a page the backend no longer matches asks for a reload and touches no speaker', async ({ page, stack }) => {
  await openPaired(page, stack);
  const connections: string[] = [];
  page.on('request', (request) => {
    if (request.url().endsWith('/connect')) connections.push(request.url());
  });

  // Altered on its way to the page: a server and a page built from one commit
  // always speak the same protocol.
  await page.route(`${URL}/health`, async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), protocol: 1_000, protocol_min: 1_000 } });
  });
  await expect(page.locator('.device-list-warning')).toHaveText(
    'La page ne correspond plus à la version du backend. Rechargez la page.',
  );

  await row(page, stack.jbl).click();
  // The next probe leaves after the click, so a connection would have too.
  await page.waitForResponse(`${URL}/health`);
  expect(connections).toEqual([]);
});

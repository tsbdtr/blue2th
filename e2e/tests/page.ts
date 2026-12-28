// SPDX-License-Identifier: MIT OR Apache-2.0

// What the scenarios do on the page. Controls are found the way a user finds
// them, by the text or the accessible name of the French interface, which is the
// language the app starts in; a class is used only where there is neither.

import type { Locator, Page } from '@playwright/test';
import { expect, URL, type Speaker, type Stack } from './stack';

export const PLAY_HERE = 'Diffuser sur cet appareil';
export const STOP_PLAYING_HERE = 'Retirer cet appareil';

/** The backend's status, which the page carries as the title of its card. */
export async function expectStatus(page: Page, status: string): Promise<void> {
  await expect(page.locator('.backend-card')).toHaveAttribute('title', status);
}

/** Types the backend's code on the settings page, already open. */
export async function typePairingCode(page: Page, stack: Stack): Promise<void> {
  await page.getByPlaceholder('Code affiché par le serveur').fill(stack.pairingCode());
  await page.getByRole('button', { name: 'Appairer', exact: true }).click();
  await expect(page.locator('.settings-hint.paired')).toHaveText('Appairé');
}

/** A paired browser on the home page, its device list loaded. */
export async function openPaired(page: Page, stack: Stack): Promise<void> {
  await page.goto(`${URL}/settings`);
  await typePairingCode(page, stack);
  await page.goto(`${URL}/`);
  await expectStatus(page, 'Backend connecté');
  await page.getByRole('button', { name: 'Charger les appareils' }).click();
  await expect(row(page, stack.jbl)).toBeVisible();
}

export function row(page: Page, speaker: Speaker): Locator {
  return page.locator('.device-row', { hasText: speaker.name });
}

export async function expectConnected(page: Page, speaker: Speaker): Promise<void> {
  await expect(row(page, speaker).getByRole('button', { name: 'Déconnecter' })).toBeVisible();
}

export async function connect(page: Page, speaker: Speaker): Promise<void> {
  await row(page, speaker).click();
  await expectConnected(page, speaker);
}

export async function select(page: Page, speaker: Speaker): Promise<void> {
  await row(page, speaker).getByRole('button', { name: PLAY_HERE }).click();
  await expect(row(page, speaker).getByRole('button', { name: STOP_PLAYING_HERE })).toBeVisible();
}

export function play(page: Page): Promise<void> {
  return page.getByRole('button', { name: 'Lire', exact: true }).click();
}

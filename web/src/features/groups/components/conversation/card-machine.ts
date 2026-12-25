/** Where someone pressed to see a person, and what the focus returns to. */
export interface CardPlace { code: string; anchor: HTMLElement; origin: HTMLElement; keyboard: boolean }

/**
 * The card of someone who wrote in the history on screen.
 * None is the start. Open shows the card of `code` beside the place that was
 * pressed. Closed shows none, but one of the person's actions may still ask
 * something, like whether to remove them.
 * A press opens a card. The same place closes it again, and another one shows
 * the card there instead, so there is never more than one. No terminal state.
 */
export type OpenCard =
  | { kind: 'none' }
  | { kind: 'open' } & CardPlace
  | { kind: 'closed'; code: string };

export type CardEvent = { kind: 'press'; place: CardPlace } | { kind: 'close' };

export const noCard: OpenCard = { kind: 'none' };

export function cardTransition(card: OpenCard, event: CardEvent): OpenCard {
  if (event.kind === 'press' && !(card.kind === 'open' && card.anchor === event.place.anchor)) return { kind: 'open', ...event.place };
  return card.kind === 'open' ? { kind: 'closed', code: card.code } : card;
}

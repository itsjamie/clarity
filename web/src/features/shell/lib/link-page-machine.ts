import type { Outcome } from '@/features/groups/session/command-outcome';
import { readDeviceCode } from '@/features/groups/session/device-code-text';
import { explain } from '@/features/groups/session/errors';

/** Where an attempt begins: with the code of a link, or with one that is typed. */
type Start = { kind: 'asked'; code: string } | { kind: 'typing'; text: string };

/**
 * The page that brings the groups of another device into this browser.
 *
 * Asked is the question about the code of the link that opened it. Typing is
 * the field where there is none. Both can say why the last attempt failed,
 * until the text changes or the next attempt begins. Linking holds the ticket
 * of one attempt, so a double click cannot start a second one and an old answer
 * changes nothing. A lost connection and the like lead back to where it began,
 * because the same code can still work.
 *
 * Refused is the code of a link that never works here: it is over, or this
 * device made it. Another leads from there to an empty field. Linked is
 * terminal. It keeps where the attempt began, because the page still shows that
 * until the groups open.
 */
export type LinkPage =
  | (Start & { problem?: string })
  | { kind: 'linking'; from: Start; code: string; ticket: symbol }
  | { kind: 'refused'; why: 'over' | 'own' }
  | { kind: 'linked'; from: Start };

export type LinkPageEvent =
  | { kind: 'type'; text: string }
  | { kind: 'link'; ticket: symbol }
  | { kind: 'settle'; ticket: symbol; outcome: Outcome }
  | { kind: 'another' };

/** The page for a link, or for someone who comes without a code. */
export const openLinkPage = (code: string | null): LinkPage => code ? { kind: 'asked', code } : { kind: 'typing', text: '' };

export function linkPageTransition(state: LinkPage, event: LinkPageEvent): LinkPage {
  switch (event.kind) {
    case 'type':
      return state.kind === 'typing' ? { kind: 'typing', text: event.text } : state;
    case 'link': {
      if (state.kind === 'asked') return { kind: 'linking', from: { kind: 'asked', code: state.code }, code: state.code, ticket: event.ticket };
      if (state.kind !== 'typing' || !state.text.trim()) return state;
      const from = { kind: 'typing', text: state.text } as const;
      const read = readDeviceCode(state.text);
      return 'code' in read ? { kind: 'linking', from, code: read.code, ticket: event.ticket } : { ...from, problem: read.problem };
    }
    case 'settle': {
      if (state.kind !== 'linking' || state.ticket !== event.ticket) return state;
      const { from } = state;
      const { outcome } = event;
      if (outcome.kind === 'done') return { kind: 'linked', from };
      if (from.kind === 'asked' && outcome.kind === 'refused') {
        if (outcome.error === 'invalidInvite') return { kind: 'refused', why: 'over' };
        if (outcome.error === 'invalid') return { kind: 'refused', why: 'own' };
      }
      return { ...from, problem: explain({ type: 'redeemDeviceLink' }, outcome) };
    }
    case 'another':
      return state.kind === 'refused' ? { kind: 'typing', text: '' } : state;
  }
}

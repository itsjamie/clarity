/**
 * How much of the window the stage has.
 *
 *   page       --toggle-->            theatre
 *   theatre    --toggle | escape-->   page
 *   page       --entered-->           fullscreen (back to page)
 *   theatre    --entered-->           fullscreen (back to theatre)
 *   fullscreen --left-->              where it was before
 *
 * `page` has the header, the bar and the panel around the stage. `theatre` fills the window and
 * `fullscreen` the screen; both leave only the stage and a bar that hides itself.
 *
 * The browser decides about full screen. `entered` and `left` report what it did, so a refused
 * request or its own Esc never leaves this out of step. Theatre cannot be toggled underneath.
 * No terminal state: the room discards it on leaving.
 */
export type StageView =
  | { kind: 'page' }
  | { kind: 'theatre' }
  | { kind: 'fullscreen'; back: 'page' | 'theatre' };

export type StageViewEvent = { kind: 'toggle' | 'escape' | 'entered' | 'left' };

export const STAGE_PAGE: StageView = { kind: 'page' };

export function stageViewTransition(view: StageView, event: StageViewEvent): StageView {
  switch (event.kind) {
    case 'toggle':
      if (view.kind === 'fullscreen') return view;
      return { kind: view.kind === 'page' ? 'theatre' : 'page' };
    case 'escape':
      return view.kind === 'theatre' ? STAGE_PAGE : view;
    case 'entered':
      return view.kind === 'fullscreen' ? view : { kind: 'fullscreen', back: view.kind };
    case 'left':
      return view.kind === 'fullscreen' ? { kind: view.back } : view;
  }
}

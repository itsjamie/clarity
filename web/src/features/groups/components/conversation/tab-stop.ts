import { createContext, useContext } from 'react';

/** What Tab finds in a message. Arrow keys move between messages, and Tab stops
 * at one only, or it would need a hundred presses to leave a history. The
 * controls inside of that one are stops while the focus is in the list.
 * Otherwise Shift+Tab from the message box would pass all of them before it
 * reaches the message. */
export type Stop = 'none' | 'message' | 'controls';

/** Whether the keyboard stops at the controls inside of a message. */
export const TabStop = createContext(true);

export const useTabStop = () => useContext(TabStop) ? 0 : -1;

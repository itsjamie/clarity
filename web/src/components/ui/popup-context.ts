import { createContext } from 'react';

/** Closes the menu or popover around a control and gives focus back. */
export const ClosePopup = createContext<() => void>(() => {});

/** Whether the items around here are one choice, so picking one clears the others. */
export const ExclusiveGroup = createContext(false);

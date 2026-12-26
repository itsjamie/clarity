import { createContext } from 'react';

/** What the server of a conversation wants to see for every GIF. Without it
 * there are only links. */
export const GifPass = createContext<string | undefined>(undefined);

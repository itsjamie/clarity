import { createContext, useContext } from 'react';

/** Opens a room link in this tab. During a call it asks first. */
export const OpenRoom = createContext<(url: string) => void>(url => window.location.assign(url));
export const useOpenRoom = () => useContext(OpenRoom);

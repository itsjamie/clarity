export const MAXIMUM_VIEWERS = 10;
export const DEFAULT_APPROVAL_VIEWERS = 4;

/** How many people a room can let in. */
export const VIEWER_LIMITS = Array.from({ length: MAXIMUM_VIEWERS }, (_, index) => index + 1);

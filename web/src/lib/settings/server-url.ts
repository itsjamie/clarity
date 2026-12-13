/** Browser signaling uses the origin serving this app. */
export function defaultServerUrl(): string {
  return window.location.origin;
}

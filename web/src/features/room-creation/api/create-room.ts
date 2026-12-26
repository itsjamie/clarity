import type { ApiError, CreateRoomResponse, RoomAccessPolicy } from '@/generated/protocol';

export interface CreateRoomInput {
  maximumViewers: number;
  expiresInSeconds: number;
  accessPolicy: RoomAccessPolicy;
  /** Required (non-empty) when `accessPolicy` is `friendsOnly`. */
  allowedFriendCodes?: string[];
}

/** Throws an error whose message can be shown, also when the signal ends it. */
export async function createRoom(input: CreateRoomInput, signal: AbortSignal): Promise<CreateRoomResponse> {
  let response: Response;
  try {
    response = await fetch('/api/v1/rooms', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      credentials: 'same-origin',
      cache: 'no-store',
      signal,
      body: JSON.stringify(input),
    });
  } catch {
    throw new Error('Can’t reach the server. Check your connection and try again.');
  }
  // A proxy in front of the server may answer with a page of its own.
  const body: unknown = await response.json().catch(() => undefined);
  if (response.ok && body) return body as CreateRoomResponse;
  throw new Error((body as Partial<ApiError> | undefined)?.message || 'The room could not be created. Try again.');
}

// Transport bridge for the web app. The frontend is served by (and talks to)
// the Axum server: commands POST to `/api/cmd/{name}` and events arrive over an
// SSE stream at `/api/events`. It runs in the browser — including the phone
// apps' WebViews.

// Event envelope ({ event, id, payload }) the `listen` handlers receive.
export type BridgeEvent<T> = { event: string; id: number; payload: T };
export type EventCallback<T> = (event: BridgeEvent<T>) => void;
export type UnlistenFn = () => void;

export const invoke = async <T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> => {
  const res = await fetch(`/api/cmd/${command}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(args ?? {}),
  });

  if (!res.ok) {
    // Reject with the backend error string so existing error/notification
    // handling keeps working unchanged.
    let message: string;
    try {
      const body = (await res.json()) as { error?: string };
      message = body?.error ?? res.statusText;
    } catch {
      message = res.statusText;
    }
    throw message;
  }

  // Commands returning `()` send an empty / "null" body.
  const text = await res.text();
  return (text.length ? JSON.parse(text) : null) as T;
};

// One shared SSE connection to the server, opened lazily on first listen() and
// reused by every subscriber.
let sharedEvents: EventSource | null = null;
const browserEvents = (): EventSource => {
  if (!sharedEvents) sharedEvents = new EventSource("/api/events");
  return sharedEvents;
};

export const listen = async <T>(
  event: string,
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  // Subscribe to the server's SSE stream, dispatch by event name, and shape each
  // message as a BridgeEvent ({ event, id, payload }).
  const source = browserEvents();
  const onMessage = (ev: Event) => {
    let payload: T;
    try {
      payload = JSON.parse((ev as MessageEvent).data) as T;
    } catch {
      return;
    }
    handler({ event, id: 0, payload });
  };
  source.addEventListener(event, onMessage);
  return () => source.removeEventListener(event, onMessage);
};

// Port forwards through the desktop app. In the app, an instance window may
// ask it to forward a port of its server to this computer over SSH (see
// docs/DESKTOP_APP.md). In a plain browser there is no app: the UI shows the
// `ssh` command to run instead.

export type Forward = { remote: number; local: number };

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

function invoker(): Invoke | null {
  const internals = (window as unknown as { __TAURI_INTERNALS__?: { invoke?: Invoke } })
    .__TAURI_INTERNALS__;
  return typeof internals?.invoke === 'function' ? internals.invoke : null;
}

/** Whether the page runs in the desktop app, which can forward ports. */
export const inDesktop = (): boolean => invoker() !== null;

function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const invoke = invoker();
  if (!invoke) return Promise.reject(new Error('Port forwarding needs the desktop app.'));
  return invoke(cmd, args).then((v) => v as T, (e) => Promise.reject(new Error(String(e))));
}

export const forwardPort = (port: number, local?: number) =>
  call<Forward>('forward_port', { port, local: local ?? null });

export const listForwards = () => call<Forward[]>('list_forwards');

export const closeForward = (local: number) => call<void>('close_forward', { local });

/** The command that forwards `port` by hand, for a browser outside the app. */
export const sshCommand = (port: number) =>
  `ssh -N -L 127.0.0.1:${port}:localhost:${port} <server>`;

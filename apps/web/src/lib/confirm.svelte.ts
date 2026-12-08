// Confirmation dialogs drawn by the page itself. The browser's
// `window.confirm` cannot be used: the desktop app's webview (wry on
// macOS) does not implement it, so it returns false at once and shows
// nothing.

export type ConfirmOptions = {
  /** Label of the button that confirms. */
  confirmLabel?: string;
  /** Label of the button that declines. */
  cancelLabel?: string;
  /** Draw the confirm button as destructive. */
  danger?: boolean;
};

type Pending = Required<ConfirmOptions> & {
  message: string;
  resolve: (ok: boolean) => void;
};

export const confirmation = $state<{ pending: Pending | null }>({ pending: null });

/** Asks the operator; resolves to true when they confirm. */
export function ask(message: string, options: ConfirmOptions = {}): Promise<boolean> {
  // A question still open is declined: only one is shown at a time.
  confirmation.pending?.resolve(false);
  return new Promise((resolve) => {
    confirmation.pending = {
      message,
      confirmLabel: options.confirmLabel ?? 'OK',
      cancelLabel: options.cancelLabel ?? 'Cancel',
      danger: options.danger ?? false,
      resolve: (ok) => {
        confirmation.pending = null;
        resolve(ok);
      },
    };
  });
}

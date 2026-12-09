// "Updating…": on while the home catches the phone up, off a moment after
// the connection opens, and never longer than `atMostMs` (a home that
// doesn't answer shows as the connection's own status instead).

export interface UpdatingTimes {
  afterOpenMs: number;
  atMostMs: number;
}

export function updatingSign(set: (on: boolean) => void, times: UpdatingTimes) {
  let after: ReturnType<typeof setTimeout> | undefined;
  let cap: ReturnType<typeof setTimeout> | undefined;
  const offSoon = () => {
    clearTimeout(after);
    after = setTimeout(() => set(false), times.afterOpenMs);
  };
  return {
    /** The home has news: on, with its cap; off soon if already connected. */
    updates(open: boolean) {
      set(true);
      clearTimeout(cap);
      cap = setTimeout(() => set(false), times.atMostMs);
      if (open) offSoon();
    },
    /** The connection's status changed, while `on` it was showing. */
    status(open: boolean, on: boolean) {
      clearTimeout(after);
      if (open && on) offSoon();
    },
  };
}

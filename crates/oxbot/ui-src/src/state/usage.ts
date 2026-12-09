// Usage alerts as toasts: which one to say, and which count as shown.
import type { UsageAlert } from "../net/protocol";

/** An alert's identity: a higher level, or a new window, is a new one. */
export const alertKey = (a: UsageAlert) => `${a.limit}:${a.resets_at_ms}:${a.level}`;

/** Of `alerts`, the one to toast now (the highest level not yet shown on
 *  this device, in a window still open), and every key that then counts
 *  as shown: the others showing at the same time go with it, and keys of
 *  alerts no longer there are let go. */
export function pickUsageToast(
  alerts: readonly UsageAlert[],
  shown: readonly string[],
  now: number,
): { say: UsageAlert | null; shown: string[] } {
  const live = alerts
    .filter((a) => (!a.resets_at_ms || a.resets_at_ms > now) && !shown.includes(alertKey(a)))
    .sort((a, b) => b.level - a.level);
  const all = alerts.map(alertKey);
  const keep = [...new Set([...shown.filter((k) => all.includes(k)), ...live.map(alertKey)])];
  return { say: live[0] ?? null, shown: keep };
}

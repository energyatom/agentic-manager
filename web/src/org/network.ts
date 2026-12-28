// Story 5.6 (EXPERIENCE State Patterns, "No internet"): whether this Mac is
// offline, by the browser's own word (the app asks no host to find out), and
// which seats' calls then wait for the network.
import { useSyncExternalStore } from "react";
import type { AccountsDto } from "../api/generated/AccountsDto";
import type { SeatDto } from "../api/generated/SeatDto";

function subscribe(changed: () => void): () => void {
  window.addEventListener("online", changed);
  window.addEventListener("offline", changed);
  return () => {
    window.removeEventListener("online", changed);
    window.removeEventListener("offline", changed);
  };
}

export function useOffline(): boolean {
  return useSyncExternalStore(subscribe, () => navigator.onLine === false);
}

/**
 * The ids of the seats whose Account's calls leave this Mac: the seat's own
 * Account, or the company default's (`AccountsDto.defaultModel` names it as
 * "<Account's name> › <model>"). None for an Account that is not known.
 */
export function cloudSeats(seats: SeatDto[], accounts: AccountsDto | null): ReadonlySet<string> {
  const cloud = (accounts?.cards ?? []).filter((card) => !card.onThisMac);
  const byDefault = cloud.some((card) => accounts?.defaultModel?.startsWith(`${card.name} › `) === true);
  return new Set(
    seats
      .filter((s) => !s.human && (s.account === null ? byDefault : cloud.some((card) => card.id === s.account)))
      .map((s) => s.id),
  );
}

// Story 5.1: words the shell shows in more than one place.
export function seatWords(count: number): string {
  return `${count} ${count === 1 ? "seat" : "seats"}`;
}

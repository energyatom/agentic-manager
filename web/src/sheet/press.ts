// Story 5.29 (DR-470): a click is a press and a release on the same element.
// What appears above a button while it is pressed moves the button away from
// the pointer, and the browser then makes no click: the press is lost. So the
// sheet takes in no answer of the server until nothing is pressed.
import type { Api } from "../api/client";

let down = false;
let ending: ReturnType<typeof setTimeout> | undefined;
const waiting: Array<() => void> = [];

function start(): void {
  clearTimeout(ending);
  down = true;
}

// One answer a task, so each is taken in whole before the next one that came.
function next(): void {
  waiting.shift()?.();
  down = waiting.length > 0;
  if (down) ending = setTimeout(next, 0);
}

// One task later, so the click of this release comes first.
function end(): void {
  if (!down) return;
  clearTimeout(ending);
  ending = setTimeout(next, 0);
}

if (typeof window !== "undefined") {
  window.addEventListener("pointerdown", start, true);
  // A drag cancels the pointer; a menu, a select's list or another window can
  // keep its release, so a key ends the press too.
  for (const kind of ["pointerup", "pointercancel", "contextmenu", "keydown"]) window.addEventListener(kind, end, true);
  // Not captured: a field's own blur does not bubble, so only the window's gets here.
  window.addEventListener("blur", end);
}

/** `answer` (or its failure), given at once when nothing is pressed, else after the release and its click. */
export function afterPress<T>(answer: Promise<T>): Promise<T> {
  return answer.then(
    (value) => (down ? new Promise<T>((give) => waiting.push(() => give(value))) : value),
    (error: unknown) => {
      if (!down) throw error;
      return new Promise<T>((_, fail) => waiting.push(() => fail(error)));
    },
  );
}

/** `api`, with each answer given `afterPress`, in the order they came. */
export function heldApi(api: Api): Api {
  return {
    get: <T>(path: string) => afterPress(api.get<T>(path)),
    post: <T>(path: string, body: unknown) => afterPress(api.post<T>(path, body)),
  };
}

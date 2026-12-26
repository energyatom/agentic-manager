// Story 5.16: a refusal as the wizard says it. The wizard names no other tool
// than the app, and some of the app's shared words do.
import { errorWords } from "../accounts/calls";
import type { ApiError } from "../api/generated/ApiError";

const NEVER_SAID = ["terminal", "command", "agentic "];

export function wizardWords(error: ApiError): string {
  if (error.code === "unreachable") {
    return "The app could not be reached. It may have stopped. Open the app again to go on.";
  }
  if (error.code === "session-required") {
    return "This page is no longer signed in. Open the app again to go on.";
  }
  const words = errorWords(error);
  const lower = words.toLowerCase();
  return NEVER_SAID.some((word) => lower.includes(word))
    ? "Something went wrong. Quit the app, open it again and try again."
    : words;
}

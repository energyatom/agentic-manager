import { createRoot } from "react-dom/client";
import { App } from "./app/App";
import { browserEnv } from "./api/session";
import "./styles/tokens.css";
import "./styles/shell.css";

// No StrictMode: its double-invoked effects would exchange the one-time
// launch code twice.
createRoot(document.getElementById("root")!).render(<App env={browserEnv()} />);

import "@fontsource-variable/ibm-plex-sans";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "@xterm/xterm/css/xterm.css";
import { createRoot } from "react-dom/client";
import App from "./App";
import "./styles.css";
import { Toasts } from "./ui";

// F5 or a stray right-click would otherwise act on the app as if it were a web page.
addEventListener("keydown", (e) => {
  if (e.key === "F5" || (e.ctrlKey && ["r", "p", "f", "g", "j", "u"].includes(e.key.toLowerCase()))) e.preventDefault();
});
addEventListener("contextmenu", (e) => {
  if (!(e.target as HTMLElement).closest("input, textarea")) e.preventDefault();
});

createRoot(document.getElementById("root")!).render(<Toasts><App /></Toasts>);

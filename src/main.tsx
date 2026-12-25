import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource/barlow-semi-condensed/latin-500.css";
import "@fontsource/barlow-semi-condensed/latin-600.css";
import "@fontsource/barlow-semi-condensed/latin-700.css";
import "@fontsource/cascadia-mono/latin-400.css";
import "@fontsource/cascadia-mono/latin-600.css";
import { invoke } from "@tauri-apps/api/core";
import App from "./App";
import { Boundary } from "./components/Boundary";
import { pickLang, setLang } from "./i18n";
import "./styles.css";

// Apply the saved theme before the first paint, so the window never flashes the wrong one.
try { if (localStorage.getItem("e7lab.theme") === "light") document.documentElement.dataset.theme = "light"; } catch { /* private mode */ }

// The window's language before the first paint: the choice saved in the window, on the command
// line or by the Windows installer, else the computer's language.
async function start() {
  const system = pickLang(null, navigator.languages ?? [navigator.language]);
  let saved: string | null = null;
  // The app learns the computer's language too: it asks a question outside the window (closing.rs).
  try { saved = await invoke<string | null>("ui_language", { system }); } catch { /* outside the app */ }
  setLang(pickLang(saved, [system]));
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <Boundary whole><App /></Boundary>
    </React.StrictMode>,
  );
}
void start();

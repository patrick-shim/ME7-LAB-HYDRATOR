import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource/barlow-semi-condensed/latin-500.css";
import "@fontsource/barlow-semi-condensed/latin-600.css";
import "@fontsource/barlow-semi-condensed/latin-700.css";
import "@fontsource/cascadia-mono/latin-400.css";
import "@fontsource/cascadia-mono/latin-600.css";
import App from "./App";
import "./styles.css";

// Apply the saved theme before the first paint, so the window never flashes the wrong one.
try { if (localStorage.getItem("e7lab.theme") === "light") document.documentElement.dataset.theme = "light"; } catch { /* private mode */ }

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);

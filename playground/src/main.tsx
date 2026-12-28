import "@jacktea/kdoc-renderer/styles.css";
import "@jacktea/kdoc-diff/styles.css";
import "@jacktea/kdoc-editor/styles.css";
import "@jacktea/kdoc-editor/theme.css";
import "./styles.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App.tsx";

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

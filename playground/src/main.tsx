import "@jacktea/kdoc-renderer/styles.css";
import "@jacktea/kdoc-diff/styles.css";
import "@jacktea/kdoc-editor/styles.css";
import "@jacktea/kdoc-editor/theme.css";
import "@jacktea/kdoc-collab/styles.css";
import "./styles.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App.tsx";

const rootEl = document.getElementById("root");
if (rootEl) {
  const e2eScenario = new URLSearchParams(window.location.search).get("e2e");
  if (e2eScenario) {
    void import("./e2e/E2eHarness.tsx").then(({ E2eHarness }) => {
      createRoot(rootEl).render(
        <StrictMode>
          <E2eHarness scenario={e2eScenario} />
        </StrictMode>,
      );
    });
  } else {
    createRoot(rootEl).render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
  }
}

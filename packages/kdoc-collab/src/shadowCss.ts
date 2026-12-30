/**
 * Shadow DOM-ready stylesheet string mirroring `src/styles.css` for hosts
 * embedding `<kdoc-editor>` with collaborative editing cursors and block focus.
 */
export const KDOC_COLLAB_SHADOW_CSS = `/* @jacktea/kdoc-collab styles — light/dark & Shadow DOM compatible */

.kdoc-collab-cursor {
  position: relative;
  display: inline;
  margin-left: -1px;
  margin-right: -1px;
  border-left: 2px solid var(--kdoc-collab-peer-color, #1a5e48);
  pointer-events: none;
  word-break: normal;
  vertical-align: text-top;
}

.kdoc-collab-cursor-label {
  position: absolute;
  top: -1.45em;
  left: -2px;
  padding: 1px 6px;
  border-radius: 4px 4px 4px 0;
  background-color: var(--kdoc-collab-peer-color, #1a5e48);
  color: #ffffff;
  font-family:
    system-ui,
    -apple-system,
    "Segoe UI",
    "Noto Sans SC",
    "PingFang SC",
    sans-serif;
  font-size: 11px;
  font-weight: 600;
  font-style: normal;
  line-height: 1.35;
  white-space: nowrap;
  user-select: none;
  pointer-events: none;
  z-index: 20;
  box-shadow: 0 1px 3px rgb(15 23 42 / 0.18);
}

.kdoc-collab-selection {
  background-color: color-mix(
    in srgb,
    var(--kdoc-collab-peer-color, #1a5e48) 22%,
    transparent
  );
  border-radius: 2px;
}

.kdoc-collab-block-focused {
  position: relative;
  box-shadow: -3px 0 0 0 var(--kdoc-collab-peer-color, #1a5e48);
  background-color: color-mix(
    in srgb,
    var(--kdoc-collab-peer-color, #1a5e48) 6%,
    transparent
  );
  border-radius: 2px;
  transition:
    box-shadow 120ms ease,
    background-color 120ms ease;
}

[data-kdoc-editor-theme="dark"] .kdoc-collab-cursor-label,
.dark .kdoc-collab-cursor-label,
[data-theme="dark"] .kdoc-collab-cursor-label {
  box-shadow: 0 1px 4px rgb(0 0 0 / 0.45);
}

[data-kdoc-editor-theme="dark"] .kdoc-collab-selection,
.dark .kdoc-collab-selection,
[data-theme="dark"] .kdoc-collab-selection {
  background-color: color-mix(
    in srgb,
    var(--kdoc-collab-peer-color, #3fb984) 32%,
    transparent
  );
}

[data-kdoc-editor-theme="dark"] .kdoc-collab-block-focused,
.dark .kdoc-collab-block-focused,
[data-theme="dark"] .kdoc-collab-block-focused {
  background-color: color-mix(
    in srgb,
    var(--kdoc-collab-peer-color, #3fb984) 12%,
    transparent
  );
}

@media (prefers-color-scheme: dark) {
  [data-kdoc-editor-theme="auto"] .kdoc-collab-selection {
    background-color: color-mix(
      in srgb,
      var(--kdoc-collab-peer-color, #3fb984) 32%,
      transparent
    );
  }

  [data-kdoc-editor-theme="auto"] .kdoc-collab-block-focused {
    background-color: color-mix(
      in srgb,
      var(--kdoc-collab-peer-color, #3fb984) 12%,
      transparent
    );
  }
}`;

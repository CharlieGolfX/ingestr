import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";
import { applyTheme } from "./lib/display.svelte";

applyTheme();

// Block the webview's default context menu & reload shortcuts in production builds.
if (!import.meta.env.DEV) {
  window.addEventListener("contextmenu", (e) => e.preventDefault());
}

export default mount(App, { target: document.getElementById("app")! });

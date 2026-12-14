import { mount } from "svelte";
import "./styles.css";
import App from "./App.svelte";

let app;
try {
  app = mount(App, {
    target: document.getElementById("app"),
  });
  window.__araMounted = true;
  document.getElementById("boot-fallback")?.remove();
} catch (error) {
  // Keep the static fallback visible instead of a blank page.
  console.error("Ára Alert boot failed", error);
  document.getElementById("boot-fallback")?.classList.add("late");
}

if ("serviceWorker" in navigator) {
  window.addEventListener("load", () => {
    navigator.serviceWorker.register("/sw.js").catch(() => {});
  });
}

export default app;

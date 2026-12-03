import { mount } from "svelte";
import "./styles.css";
import { applyThemeToDom, getStoredTheme } from "./theme";
import LauncherApp from "./LauncherApp.svelte";

applyThemeToDom(getStoredTheme());

const target = document.getElementById("launcher");
if (target) {
  mount(LauncherApp, { target });
}

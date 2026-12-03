import { mount } from "svelte";
import "./styles.css";
import { applyThemeToDom, getStoredTheme } from "./theme";
import App from "./App.svelte";

applyThemeToDom(getStoredTheme());

const target = document.getElementById("app");
if (target) {
  mount(App, { target });
}

import { mount } from "svelte";
import "./styles.css";
import HudApp from "./HudApp.svelte";

const target = document.getElementById("hud");
if (target) {
  mount(HudApp, { target });
}

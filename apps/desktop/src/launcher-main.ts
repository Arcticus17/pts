import { mount } from "svelte";
import "./styles.css";
import LauncherApp from "./LauncherApp.svelte";

const target = document.getElementById("launcher");
if (target) {
  mount(LauncherApp, { target });
}

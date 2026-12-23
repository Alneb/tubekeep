import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";
import Shared from "./Shared.svelte";
import { watchNotch } from "./lib/notch.js";
import { applyTheme } from "./lib/settings.svelte.js";

watchNotch();
applyTheme(); // before the first paint: no flash of the wrong palette
// A share link (`/s/l/<token>/v/<id>`, `/s/l/<token>` of a video, or `/s/v/<id>`): the watch page, read-only.
const shared = location.pathname.startsWith("/s/");
mount(shared ? Shared : App, { target: document.getElementById("app") });

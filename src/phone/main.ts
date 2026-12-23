import "@xterm/xterm/css/xterm.css";
import "../preview.css";
import "./styles.css";
import { PhoneApp } from "./app";

new PhoneApp(document.querySelector<HTMLElement>("#app")!).start();

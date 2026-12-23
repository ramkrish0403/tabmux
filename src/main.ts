import "./preview.css";
import "./styles.css";
import { TabmuxApp } from "./ui";

const root = document.getElementById("app");
if (!root) {
  throw new Error("Missing #app mount root");
}

const app = new TabmuxApp(root);
void app.start();

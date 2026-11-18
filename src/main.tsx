import "@fontsource-variable/inter";
import "./index.css";
import React from "react";
import ReactDOM from "react-dom/client";
import { Island } from "./island/Island";
import { SettingsWindow } from "./settings/SettingsWindow";
import { Dock } from "./dock/Dock";

const Root = { "#settings": SettingsWindow, "#dock": Dock }[window.location.hash] ?? Island;

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <Root />
  </React.StrictMode>,
);

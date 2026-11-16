import "@fontsource-variable/inter";
import "./index.css";
import React from "react";
import ReactDOM from "react-dom/client";
import { Island } from "./island/Island";
import { SettingsWindow } from "./settings/SettingsWindow";

const Root = window.location.hash === "#settings" ? SettingsWindow : Island;

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <Root />
  </React.StrictMode>,
);

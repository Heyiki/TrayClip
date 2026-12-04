import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { I18nProvider } from "./lib/i18n";
import { isMac } from "./lib/platform";
import "./index.css";

const label = getCurrentWindow().label;

// Add platform class for macOS-specific styling (e.g. window border-radius)
if (isMac) {
    document.documentElement.classList.add("is-mac");
}

document.addEventListener("contextmenu", (e) => {
    const el = e.target as HTMLElement;
    if (el.tagName !== "INPUT" && el.tagName !== "TEXTAREA" && !el.isContentEditable) {
        e.preventDefault();
    }
});

async function mount() {
    const { default: Root } = await (label === "url-toast" ? import("./UrlToast") : import("./App"));
    ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
        <I18nProvider>
            <Root />
        </I18nProvider>,
    );
}
void mount();

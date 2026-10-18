const { invoke } = window.__TAURI__.core;

const form = document.getElementById("settings-form");
const statusMsg = document.getElementById("status-msg");
const toggleKeyBtn = document.getElementById("toggle-key");
const apiKeyInput = document.getElementById("api_key");
const manualHotkeyInput = document.getElementById("hotkey_manual_translate");

async function loadConfig() {
  try {
    const config = await invoke("get_config");
    apiKeyInput.value = config.api_key || "";
    document.getElementById("target_lang").value = config.target_lang || "";
    document.getElementById("hotkey").value = config.hotkey || "";
    manualHotkeyInput.value = config.hotkey_manual_translate || "";
    document.getElementById("hotkey_screen_translate").value =
      config.hotkey_screen_translate || "";
    document.getElementById("hotkey_linux_selection").value =
      config.hotkey_linux_selection || "";
    document.getElementById("auto_dismiss_seconds").value =
      config.auto_dismiss_seconds ?? 5;
  } catch (e) {
    showStatus("Failed to load config: " + e, true);
  }
}

form.addEventListener("submit", async (e) => {
  e.preventDefault();
  const saveBtn = document.getElementById("save-btn");
  saveBtn.disabled = true;
  statusMsg.textContent = "";
  statusMsg.className = "";
  manualHotkeyInput.value = manualHotkeyInput.value.trim() || "Alt+Shift+T";

  const linuxSel = document.getElementById("hotkey_linux_selection").value.trim();
  const newConfig = {
    api_key: apiKeyInput.value.trim(),
    target_lang: document.getElementById("target_lang").value.trim(),
    hotkey: document.getElementById("hotkey").value.trim(),
    hotkey_manual_translate: manualHotkeyInput.value,
    hotkey_screen_translate:
      document.getElementById("hotkey_screen_translate").value.trim() || "Alt+Shift+S",
    hotkey_linux_selection: linuxSel || null,
    auto_dismiss_seconds: parseInt(
      document.getElementById("auto_dismiss_seconds").value,
      10
    ) || 5,
  };

  try {
    await invoke("save_config_cmd", { newConfig });
    showStatus("Settings saved", false);
  } catch (e) {
    showStatus(e, true);
  } finally {
    saveBtn.disabled = false;
  }
});

toggleKeyBtn.addEventListener("click", () => {
  const isPassword = apiKeyInput.type === "password";
  apiKeyInput.type = isPassword ? "text" : "password";
  toggleKeyBtn.textContent = isPassword ? "Hide" : "Show";
});

function showStatus(msg, isError) {
  statusMsg.textContent = msg;
  statusMsg.className = isError ? "error" : "success";
}

loadConfig();

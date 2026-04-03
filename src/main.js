const { listen, emit } = window.__TAURI__.event;
const { writeText } = window.__TAURI__.clipboardManager;
const { getCurrentWindow } = window.__TAURI__.window;

let dismissTimer = null;

function showTranslation({ text, auto_dismiss_seconds }) {
  console.log("[clip-translate] Showing translation:", text);
  const el = document.getElementById("translation-text");
  el.textContent = text;

  // Reset auto-dismiss
  if (dismissTimer) clearTimeout(dismissTimer);
  dismissTimer = setTimeout(() => {
    getCurrentWindow().hide();
  }, auto_dismiss_seconds * 1000);
}

// Listen for translation data from the backend (persistent listener)
listen("show-translation", (event) => {
  showTranslation(event.payload);
});

// Signal ready after listener is set up
emit("tooltip-ready");

// Pause auto-dismiss on hover
const tooltip = document.getElementById("tooltip");
tooltip.addEventListener("mouseenter", () => {
  if (dismissTimer) {
    clearTimeout(dismissTimer);
    dismissTimer = null;
  }
});

// Resume auto-dismiss on mouse leave
tooltip.addEventListener("mouseleave", () => {
  dismissTimer = setTimeout(() => {
    getCurrentWindow().hide();
  }, 3000);
});

// Close button — hide instead of close so the window can be reused
document.getElementById("close-btn").addEventListener("click", () => {
  getCurrentWindow().hide();
});

// Copy button
document.getElementById("copy-btn").addEventListener("click", async () => {
  const text = document.getElementById("translation-text").textContent;
  await writeText(text);
  const msg = document.getElementById("copied-msg");
  msg.style.display = "inline";
  setTimeout(() => {
    msg.style.display = "none";
  }, 1500);
});

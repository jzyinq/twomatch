const { invoke } = window.__TAURI__.core;
const { writeText } = window.__TAURI__.clipboardManager;

const body = document.body;
const selectionEl = document.getElementById("selection");
const blocksEl = document.getElementById("blocks");
const sizeLabel = document.getElementById("size-label");
const toolbar = document.getElementById("toolbar");
const statusEl = document.getElementById("status");

const MIN_SIZE = 8;

let drag = null; // { x0, y0 } while dragging, CSS pixels
let rect = null; // current selection { x, y, w, h }, CSS pixels
let result = null;
let requestId = 0;

function setState(state) {
  body.classList.remove("selecting", "working", "done", "failed");
  body.classList.add(state);
}

function close() {
  invoke("close_screen_overlay");
}

function layoutSelection() {
  body.classList.toggle("has-selection", !!rect);
  if (!rect) return;
  Object.assign(selectionEl.style, {
    left: `${rect.x}px`,
    top: `${rect.y}px`,
    width: `${rect.w}px`,
    height: `${rect.h}px`,
  });
  const dpr = window.devicePixelRatio;
  sizeLabel.textContent = `${Math.round(rect.w * dpr)} × ${Math.round(rect.h * dpr)}`;
}

function placeToolbar() {
  const margin = 8;
  const tb = toolbar.getBoundingClientRect();
  let top = rect.y + rect.h + margin;
  if (top + tb.height > window.innerHeight) top = rect.y - tb.height - margin;
  if (top < 0) top = rect.y + margin;
  const left = Math.min(Math.max(rect.x, margin), window.innerWidth - tb.width - margin);
  toolbar.style.top = `${top}px`;
  toolbar.style.left = `${left}px`;
}

function showStatus(text, state) {
  setState(state);
  statusEl.textContent = text;
  placeToolbar();
}

async function translateSelection() {
  const id = ++requestId;
  blocksEl.replaceChildren();
  result = null;
  showStatus("Recognizing text…", "working");

  const dpr = window.devicePixelRatio;
  try {
    const res = await invoke("translate_screen_region", {
      x: Math.round(rect.x * dpr),
      y: Math.round(rect.y * dpr),
      width: Math.round(rect.w * dpr),
      height: Math.round(rect.h * dpr),
    });
    if (id !== requestId) return; // a newer selection replaced this one
    result = res;
    renderBlocks(res.blocks);
    const from = res.detected_source_language || "?";
    showStatus(
      `${from} → ${res.target_lang} · ${res.blocks.length} block(s) · OCR ${res.ocr_ms} ms, DeepL ${res.translate_ms} ms`,
      "done"
    );
  } catch (e) {
    if (id !== requestId) return;
    showStatus(String(e), "failed");
  }
}

// OCR line boxes are about as tall as the font size, so the original text's
// font size and line pitch can be recovered from them (in CSS pixels).
function measureBlock(b, dpr) {
  const fontSize = b.line_height / dpr;
  const pitch =
    b.line_count > 1 ? (b.h / dpr - fontSize) / (b.line_count - 1) : fontSize * 1.25;
  return { fontSize, pitch: Math.max(pitch, fontSize * 1.05) };
}

function renderBlocks(blocks) {
  const dpr = window.devicePixelRatio;
  const pad = 2; // cover anti-aliased edges of the original glyphs
  for (const b of blocks) {
    const el = document.createElement("div");
    el.className = "block";
    el.textContent = b.text;
    el.title = b.source;
    // Lay text out on the original line pitch: each row is one pitch tall with
    // the glyphs centred in it, so the box starts half a line gap above the
    // first line and ends half a gap below the last.
    const { fontSize, pitch } = measureBlock(b, dpr);
    const gap = (pitch - fontSize) / 2;
    Object.assign(el.style, {
      left: `${b.x / dpr - pad}px`,
      top: `${b.y / dpr - gap}px`,
      width: `${b.w / dpr + pad * 2}px`,
      height: `${pitch * b.line_count}px`,
      background: b.background,
      color: b.color,
    });
    el.addEventListener("mousedown", (e) => e.stopPropagation());
    el.addEventListener("click", async () => {
      await writeText(b.text);
      flashStatus("Block copied");
    });
    blocksEl.appendChild(el);
    fitText(el, b, dpr);
  }
}

// Use the original font size and line pitch, and shrink (keeping the
// pitch-to-size ratio) only as far as needed for the translation to fit.
// Below 85% legibility wins: the box grows downwards instead.
function fitText(el, block, dpr) {
  const { fontSize, pitch } = measureBlock(block, dpr);
  const maxSize = Math.max(9, fontSize);
  const lineRatio = Math.min(1.8, pitch / fontSize);
  el.style.lineHeight = String(lineRatio);
  const overflows = () =>
    el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1;
  const apply = (size) => (el.style.fontSize = `${size}px`);

  apply(maxSize);
  if (!overflows()) return;

  const minSize = Math.max(8, maxSize * 0.85);
  let lo = minSize;
  let hi = maxSize;
  apply(lo);
  if (overflows()) {
    el.style.minHeight = el.style.height;
    el.style.height = "auto";
    return;
  }
  while (hi - lo > 0.25) {
    const mid = (lo + hi) / 2;
    apply(mid);
    if (overflows()) hi = mid;
    else lo = mid;
  }
  apply(lo);
}

let flashTimer = null;
function flashStatus(text) {
  const previous = statusEl.dataset.base || statusEl.textContent;
  statusEl.dataset.base = previous;
  statusEl.textContent = text;
  clearTimeout(flashTimer);
  flashTimer = setTimeout(() => {
    statusEl.textContent = statusEl.dataset.base;
    delete statusEl.dataset.base;
  }, 1200);
}

document.addEventListener("mousedown", (e) => {
  if (e.button !== 0 || toolbar.contains(e.target)) return;
  // Clicking outside a finished selection starts a new one.
  requestId++;
  result = null;
  blocksEl.replaceChildren();
  drag = { x0: e.clientX, y0: e.clientY };
  rect = { x: e.clientX, y: e.clientY, w: 0, h: 0 };
  setState("selecting");
  layoutSelection();
});

document.addEventListener("mousemove", (e) => {
  if (!drag) return;
  rect = {
    x: Math.min(drag.x0, e.clientX),
    y: Math.min(drag.y0, e.clientY),
    w: Math.abs(e.clientX - drag.x0),
    h: Math.abs(e.clientY - drag.y0),
  };
  layoutSelection();
});

document.addEventListener("mouseup", (e) => {
  if (e.button !== 0 || !drag) return;
  drag = null;
  if (rect.w < MIN_SIZE || rect.h < MIN_SIZE) {
    rect = null;
    layoutSelection();
    return;
  }
  translateSelection();
});

document.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  close();
});

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") close();
  if (e.key === " " && result) body.classList.add("peek");
  if ((e.ctrlKey && e.key === "c") || e.key === "Enter") copyAll();
});

document.addEventListener("keyup", (e) => {
  if (e.key === " ") body.classList.remove("peek");
});

async function copyAll() {
  if (!result) return;
  await writeText(result.blocks.map((b) => b.text).join("\n\n"));
  flashStatus("Translation copied");
}

const peekBtn = document.getElementById("peek-btn");
peekBtn.addEventListener("mousedown", () => body.classList.add("peek"));
document.addEventListener("mouseup", () => body.classList.remove("peek"));
document.getElementById("copy-btn").addEventListener("click", copyAll);
document.getElementById("close-btn").addEventListener("click", close);

invoke("screen_overlay_ready");

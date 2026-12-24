// Headless UI tests for pask-gui via `nsh test`.
//
// The app's initial channel selection comes from PASK_GUI_CHANNELS, else the
// user's saved config (`channels` in config.toml), else the built-in default.
// The tests therefore pin the selection themselves through the channel pills,
// so they do not depend on the machine's saved config. nsh's test runner gives
// the test no way to set environment variables for the app (its `process.env`
// only exposes LANG, LC_ALL and TERM), so pinning is done through the UI.
import { expect, open, test } from "nsh/test";
import type { App } from "nsh/test";

const ALL_CHANNELS = ["元宝", "秘塔", "智谱", "Kimi", "Kagi", "ChatGPT", "Gemini", "豆包"];
// The channels the streaming assertions below were written for.
const PINNED_CHANNELS = ["元宝", "秘塔", "智谱"];

// A channel pill in the top bar is the first occurrence of its label. Its text
// is blue when selected (#1d4ed8 in light, #93c5fd in dark appearance) and muted
// otherwise.
function pillSelected(app: App, label: string): boolean {
  const color = app.spanStyle(`text:${label} >> nth=0`).color.toLowerCase();
  return color.startsWith("#1d4ed8") || color.startsWith("#93c5fd");
}

async function pinChannels(app: App, wanted: string[]) {
  // Select the wanted channels first, so at least one channel stays selected
  // while the others are switched off (the app keeps at least one selected).
  for (const label of wanted) {
    if (!pillSelected(app, label)) {
      await app.press(`text:${label} >> nth=0`);
      await app.waitUntil(() => pillSelected(app, label));
    }
  }
  for (const label of ALL_CHANNELS) {
    if (!wanted.includes(label) && pillSelected(app, label)) {
      await app.press(`text:${label} >> nth=0`);
      await app.waitUntil(() => !pillSelected(app, label));
    }
  }
  await app.waitUntil(() =>
    ALL_CHANNELS.every((label) => pillSelected(app, label) === wanted.includes(label)),
  );
}

async function openPinned() {
  const app = await open(".", { width: 1280, height: 800 });
  await app.waitFor("text:Ask");
  await pinChannels(app, PINNED_CHANNELS);
  return app;
}

const hasText = (app: App, text: string) => app.texts().includes(text);

test("renders channel selector and toggles solo/login/theme controls", async () => {
  const app = await open(".", { width: 1280, height: 800 });
  await app.waitFor("text:Ask");
  const texts = app.texts();
  expect(texts).toContain("pask");
  for (const label of ALL_CHANNELS) expect(texts).toContain(label);

  // Toggle Solo mode using the toolbar button
  await app.press("Solo >> nth=0");
  await app.waitFor("All Columns");
  await app.press("All Columns");
  await app.waitFor("text:Solo");

  // Open Login Manager panel
  await app.press("Logins");
  await app.waitFor("Channel Login Status (opens browser via pask login)");
  await app.press("Close");
  await app.waitFor("Channel Login Status (opens browser via pask login)", { state: "gone" });

  // Cycle theme
  await app.press("Theme: Auto");
  await app.waitFor("Theme: Light");
  await app.press("Theme: Light");
  await app.waitFor("Theme: Dark");
});

test("pins the channel selection regardless of the saved config", async () => {
  const app = await openPinned();
  expect(app.texts()).toContain("3 channels active");
  for (const label of PINNED_CHANNELS) {
    expect(hasText(app, `${label} · Ready`)).toBe(true);
  }
  expect(hasText(app, "豆包 · Ready")).toBe(false);
});

test("streams side-by-side answers, supports follow-up and new chat in mock mode", async () => {
  const app = await openPinned();

  // Ask a question
  await app.type("id:question-input", "Rust quickselect");
  await app.press("text:Ask");

  // Wait for mock streaming answers to appear from the pinned channels
  await app.waitFor("元宝 · 回答", { timeout: 5000 });
  await app.waitFor("秘塔 · 搜索综合", { timeout: 5000 });
  await app.waitFor("智谱清言 · 解析", { timeout: 5000 });
  await app.waitUntil(() => hasText(app, "History (1)"));

  // Wait for turn to finish (Stop -> Ask)
  await app.waitFor("text:Ask", { timeout: 5000 });

  // Send a follow-up question
  await app.type("id:question-input", "时间复杂度");
  await app.press("text:Ask");
  await app.waitFor("（第 2 轮追问上下文已保持）", { timeout: 5000 });
  await app.waitUntil(() => hasText(app, "History (2)"));

  // Reset conversation: every pinned column goes back to its Ready placeholder
  await app.waitFor("text:Ask", { timeout: 5000 });
  await app.press("New Chat");
  for (const label of PINNED_CHANNELS) {
    await app.waitUntil(() => hasText(app, `${label} · Ready`));
  }
  await app.waitUntil(() => hasText(app, "History (2)"));
});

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


test("mobile/android viewport renders compact top bar, channel picker sheet, and horizontal tabs", async () => {
  const app = await open(".", { width: 412, height: 915 });
  await app.waitFor("text:发送");

  const texts = app.texts();
  expect(texts).toContain("pask");
  expect(texts).toContain("对比");
  expect(texts).toContain("一键群发 · 多 AI 对比");
  expect(texts).toContain("新对话");
  expect(texts).toContain("历史");
  expect(texts).toContain("账号");

  // Open channel multi-select sheet
  await app.press("id:mobile-channel-picker-btn");
  await app.waitFor("完成");
  const pickerTexts = app.texts();
  for (const label of ALL_CHANNELS) {
    expect(pickerTexts.some((t) => t === label || t === `✓ ${label}`)).toBe(true);
  }
  await app.press("text:完成");
  await app.waitFor("text:完成", { state: "gone" });

  // Open and close login sheet
  await app.press("text:账号");
  await app.waitFor("渠道账号与登录状态");
  await app.press("text:关闭");
  await app.waitFor("渠道账号与登录状态", { state: "gone" });
});

test("mobile/android viewport streams answers, switches channel tabs, and supports compare view", async () => {
  const app = await open(".", { width: 412, height: 915 });
  await app.waitFor("text:发送");

  // Pin to 元宝, 秘塔, 智谱 via the mobile channel picker sheet
  await app.press("id:mobile-channel-picker-btn");
  await app.waitFor("完成");
  for (const label of PINNED_CHANNELS) {
    if (!app.texts().includes(`✓ ${label}`)) {
      await app.press(`text:${label} >> nth=0`);
      await app.waitUntil(() => app.texts().includes(`✓ ${label}`));
    }
  }
  for (const label of ALL_CHANNELS) {
    if (!PINNED_CHANNELS.includes(label) && app.texts().includes(`✓ ${label}`)) {
      await app.press(`text:✓ ${label}`);
      await app.waitUntil(() => !app.texts().includes(`✓ ${label}`));
    }
  }
  await app.press("text:完成");
  await app.waitFor("text:完成", { state: "gone" });

  // Ask a question in mock mode
  await app.type("id:question-input", "Rust quickselect");
  await app.press("id:mobile-send-btn");

  // Wait for streaming to finish
  await app.waitFor("text:发送", { timeout: 5000 });
  await app.waitFor("元宝 · 回答", { timeout: 5000 });

  // Switch to 秘塔 tab
  await app.press("text:秘塔");
  await app.waitFor("秘塔 · 搜索综合", { timeout: 5000 });

  // Switch to 智谱 tab
  await app.press("text:智谱");
  await app.waitFor("智谱清言 · 解析", { timeout: 5000 });

  // Switch to 对比 (Compare) overview tab — all 3 channels visible stacked
  await app.press("id:mobile-tab-compare");
  await app.waitFor("对比问题：Rust quickselect", { timeout: 5000 });
  await app.waitFor("元宝 · 回答", { timeout: 5000 });
  await app.waitFor("秘塔 · 搜索综合", { timeout: 5000 });
  await app.waitFor("智谱清言 · 解析", { timeout: 5000 });

  // New Chat resets back to empty state
  await app.press("text:新对话");
  await app.waitFor("一键群发 · 多 AI 对比", { timeout: 5000 });
});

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

// While the desktop sidebar is open, its channel pill is the first occurrence
// of the channel's label. Its text is blue when selected (#4338ca in light,
// #c7d2fe in dark appearance) and muted otherwise.
function pillSelected(app: App, label: string): boolean {
  const color = app.spanStyle(`text:${label} >> nth=0`).color.toLowerCase();
  return color.startsWith("#4338ca") || color.startsWith("#c7d2fe");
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
  await app.waitFor("id:desktop-send-btn");
  await pinChannels(app, PINNED_CHANNELS);
  return app;
}

const hasText = (app: App, text: string) => app.texts().includes(text);

test("renders channel selector and toggles solo/login/theme controls", async () => {
  const app = await open(".", { width: 1280, height: 800 });
  await app.waitFor("id:desktop-send-btn");
  const texts = app.texts();
  expect(texts).toContain("pask");
  for (const label of ALL_CHANNELS) expect(texts).toContain(label);
  expect(app.count("id:desktop-starter")).toBe(4);
  const input = app.layout("id:question-input")!;
  const actions = app.layout("id:desktop-composer-actions")!;
  expect(input.y + input.height).toBeLessThanOrEqual(actions.y);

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

test("drags the sidebar and remembers its width when reopened", async () => {
  const app = await openPinned();
  const sidebar = "id:desktop-sidebar";
  const handle = "label:调整侧栏宽度";
  const initial = app.layout(sidebar)!.width;
  const inputBefore = app.layout("id:desktop-composer")!.x;
  await app.drag(handle, { x: 72, y: 0 });
  const widened = app.layout(sidebar)!.width;
  expect(widened).toBeGreaterThan(initial + 50);
  expect(app.layout("id:desktop-composer")!.x).toBeGreaterThan(inputBefore);
  await app.press("id:sidebar-toggle");
  await app.waitFor(sidebar, { state: "gone" });
  await app.press("id:sidebar-toggle");
  await app.waitFor(sidebar);
  expect(app.layout(sidebar)!.width).toBe(widened);
  await app.drag(handle, { x: -250, y: 0 });
  expect(app.layout(sidebar)!.width).toBe(184);
});

test("drags channel widths independently and preserves them across Solo", async () => {
  const app = await openPinned();
  await app.type("id:question-input", "Rust quickselect");
  await app.press("id:desktop-send-btn");
  await app.waitFor("label:发送");
  const column = (index: number) => app.layout(`id:desktop-answer-column >> nth=${index}`)!;
  const handles = "label:/^调整.+列宽$/";
  const before = column(0).width;
  await app.drag(`${handles} >> nth=0`, { x: 85, y: 0 });
  const widened = column(0).width;
  expect(widened).toBeGreaterThan(before + 60);
  const secondBefore = column(1).width;
  await app.drag(`${handles} >> nth=1`, { x: 40, y: 0 });
  expect(column(1).width).toBeGreaterThan(secondBefore + 25);
  expect(column(0).width).toBe(widened);
  await app.press("text:Solo >> nth=0");
  await app.waitFor("text:All Columns");
  expect(app.count(handles)).toBe(0);
  expect(column(0).width).toBeGreaterThan(widened);
  await app.press("text:All Columns");
  await app.waitFor(`${handles} >> nth=0`);
  expect(column(0).width).toBe(widened);

  await app.drag(`${handles} >> nth=0`, { x: -220, y: 0 });
  expect(column(0).width).toBe(240);
  expect(column(1).width).toBeGreaterThan(secondBefore + 25);
});

test("preserves answer column width on a narrow desktop", async () => {
  const app = await openPinned();
  await app.type("id:question-input", "Rust quickselect");
  await app.press("id:desktop-send-btn");
  await app.waitFor("label:发送");
  await app.setViewport(740, 680);
  await app.waitFor("id:desktop-sidebar", { state: "gone" });
  const area = app.layout("id:desktop-columns")!;
  const lastColumn = "id:desktop-answer-column >> nth=2";
  const last = app.layout(lastColumn)!;
  expect(last.width).toBeGreaterThanOrEqual(240);
  expect(last.height).toBeGreaterThan(0);
  expect(last.x + last.width).toBeGreaterThan(area.x + area.width);

  await app.scroll("id:desktop-columns", 300);
  expect(app.layout(lastColumn)!.x).toBeLessThan(last.x);

  // Narrow windows start with the sidebar hidden, but they can still open it.
  await app.press("id:sidebar-toggle");
  await app.waitFor("id:desktop-sidebar");
  expect(app.layout("id:desktop-columns")!.width).toBeLessThan(area.width);
  const composer = app.layout("id:desktop-composer")!;
  expect(composer.x + composer.width).toBeLessThanOrEqual(740);
});

test("streams side-by-side answers, supports follow-up and new chat in mock mode", async () => {
  const app = await openPinned();

  // Ask a question
  await app.type("id:question-input", "Rust quickselect");
  await app.press("id:desktop-send-btn");

  // Wait for mock streaming answers to appear from the pinned channels
  await app.waitFor("元宝 · 回答", { timeout: 5000 });
  await app.waitFor("秘塔 · 搜索综合", { timeout: 5000 });
  await app.waitFor("智谱清言 · 解析", { timeout: 5000 });
  await app.waitFor("id:desktop-history-item");
  await app.waitFor("label:发送", { timeout: 5000 });
  const area = app.layout("id:desktop-columns")!;
  const last = app.layout("id:desktop-answer-column >> nth=2")!;
  expect(last.x + last.width).toBeLessThanOrEqual(area.x + area.width);

  // Send a follow-up question
  await app.type("id:question-input", "时间复杂度");
  await app.press("id:desktop-send-btn");
  await app.waitFor("（第 2 轮追问上下文已保持）", { timeout: 5000 });
  await app.waitFor("label:发送", { timeout: 5000 });
  expect(app.count("id:desktop-history-item")).toBe(1);
  await app.waitFor("Rust quickselect · 2 轮");

  // The two answers in one channel copy different Markdown, not the latest answer twice.
  const copy = "id:desktop-answer-column >> nth=0 >> id:desktop-answer-copy";
  expect(app.count(copy)).toBe(2);
  await app.press(`${copy} >> nth=0`);
  await app.waitUntil(() => app.clipboard()?.includes("Rust quickselect") ?? false);
  await app.scroll("id:desktop-answer-scroll >> nth=0", 430);
  await app.press(`${copy} >> nth=1`);
  await app.waitUntil(() => app.clipboard()?.includes("第 2 轮追问上下文已保持") ?? false);

  // Reset conversation: every pinned column goes back to its Ready placeholder
  await app.press("id:desktop-new-chat");
  await app.waitFor("id:desktop-welcome");
  for (const label of PINNED_CHANNELS) {
    await app.waitUntil(() => hasText(app, `${label} · Ready`));
  }
  expect(app.count("id:desktop-history-item")).toBe(1);

  await app.type("id:question-input", "Separate conversation");
  await app.press("id:desktop-send-btn");
  await app.waitFor("Separate conversation · 1 轮");
  expect(app.count("id:desktop-history-item")).toBe(2);
  expect(hasText(app, "（第 2 轮追问上下文已保持）")).toBe(false);

  await app.press("id:sidebar-toggle");
  await app.waitFor("id:desktop-sidebar", { state: "gone" });
  await app.press("id:sidebar-toggle");
  await app.waitFor("id:desktop-sidebar");
  await app.press("id:desktop-history-item >> nth=1");
  await app.waitFor("（第 2 轮追问上下文已保持）");
  expect(app.value("id:question-input")).toBe("");
  expect(app.count("id:desktop-welcome")).toBe(0);
  expect(app.count(copy)).toBe(2);

  await app.type("id:question-input", "恢复后追问");
  await app.press("id:desktop-send-btn");
  await app.waitFor("（第 3 轮追问上下文已保持）");
  await app.waitFor("Rust quickselect · 3 轮");
  expect(app.count("id:desktop-history-item")).toBe(2);

  // Seed a fresh app from the stored history, with one channel mapping missing.
  const key = "pask.conversations.v1";
  const saved = JSON.parse(app.storage()[key]);
  delete saved[0].resume.mock.metaso;
  const reopened = await open(".", {
    width: 1280, height: 800, storage: { [key]: JSON.stringify(saved) },
  });
  await reopened.waitFor("id:desktop-welcome");
  await reopened.press("id:desktop-history-item >> nth=0");
  await reopened.waitFor("（第 3 轮追问上下文已保持）");
  await reopened.type("id:question-input", "重启后追问");
  await reopened.press("id:desktop-send-btn");
  await reopened.waitFor("Rust quickselect · 4 轮");
  expect(reopened.count("text:（第 4 轮追问上下文已保持）")).toBe(2);
});


test("mobile/android viewport renders one top bar with channel tabs and a Settings button", async () => {
  const app = await open(".", { width: 412, height: 915 });
  await app.waitFor("id:mobile-send-btn");

  const texts = app.texts();
  expect(texts).toContain("对比");
  expect(texts).toContain("Pask");
  expect(texts).toContain("+ 渠道");
  expect(texts).toContain("一键群发 · 多 AI 对比");
  // The old first banner row is gone.
  expect(texts).not.toContain("pask");
  expect(texts.some((t) => t.includes("个渠道"))).toBe(false);
  expect(texts).not.toContain("新对话");
  expect(texts.some((t) => t.startsWith("群发目标"))).toBe(false);

  // Open the unified Settings sheet
  await app.press("id:mobile-composer-channels");
  await app.waitFor("id:mobile-settings-done");
  const sheet = app.texts();
  expect(sheet.some((t) => t.startsWith("渠道配置"))).toBe(true);
  expect(sheet).toContain("主题");
  expect(sheet).toContain("自动");
  expect(sheet).toContain("浅色");
  expect(sheet).toContain("深色");
  expect(sheet).toContain("对话与账号");
  expect(sheet).toContain("新对话");
  expect(sheet).toContain("账号状态");
  for (const label of ALL_CHANNELS) {
    expect(sheet.some((t) => t === label || t === `✓ ${label}`)).toBe(true);
  }

  // Theme segmented buttons
  await app.press("text:深色");
  await app.waitUntil(() => {
    const c = app.spanStyle("text:深色").color.toLowerCase();
    return c.startsWith("#c7d2fe");
  });
  await app.press("text:浅色");
  await app.waitUntil(() => {
    const c = app.spanStyle("text:浅色").color.toLowerCase();
    return c.startsWith("#4338ca");
  });

  // Close via 完成, reopen from the + 渠道 pill, and close via 完成 again
  await app.press("id:mobile-settings-done");
  await app.waitFor("id:mobile-settings-done", { state: "gone" });
  await app.press("id:mobile-composer-channels");
  await app.waitFor("id:mobile-settings-done");
  await app.press("id:mobile-settings-done");
  await app.waitFor("id:mobile-settings-done", { state: "gone" });
});

async function pinMobileChannels(app: App, wanted: string[]) {
  await app.press("id:mobile-composer-channels");
  await app.waitFor("id:mobile-settings-done");
  for (const label of wanted) {
    if (!app.texts().includes(`✓ ${label}`)) {
      await app.press(`text:${label} >> nth=0`);
      await app.waitUntil(() => app.texts().includes(`✓ ${label}`));
    }
  }
  for (const label of ALL_CHANNELS) {
    if (!wanted.includes(label) && app.texts().includes(`✓ ${label}`)) {
      await app.press(`text:✓ ${label}`);
      await app.waitUntil(() => !app.texts().includes(`✓ ${label}`));
    }
  }
  await app.press("id:mobile-settings-done");
  await app.waitFor("id:mobile-settings-done", { state: "gone" });
}

test("mobile/android viewport streams answers, switches channel tabs, and supports compare view", async () => {
  const app = await open(".", { width: 412, height: 915 });
  await app.waitFor("id:mobile-send-btn");

  // Pin to 元宝, 秘塔, 智谱 via the Settings sheet
  await pinMobileChannels(app, PINNED_CHANNELS);

  // Ask a question in mock mode
  await app.type("id:question-input", "Rust quickselect");
  await app.press("id:mobile-send-btn");

  // Wait for streaming to finish
  await app.waitFor("id:mobile-send-btn", { timeout: 5000 });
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

  // History opens the saved conversation, without filling or submitting the composer.
  await app.press("id:mobile-composer-channels");
  await app.waitFor("id:mobile-settings-done");
  await app.waitUntil(() => app.texts().some((t) => t.startsWith("历史记录")));
  await app.press("id:mobile-history-item");
  await app.waitFor("id:mobile-settings-done", { state: "gone" });
  await app.waitFor("元宝 · 回答");
  expect(app.value("id:question-input")).toBe("");

  // New Chat from Settings resets back to empty state and closes the sheet
  await app.press("id:mobile-composer-channels");
  await app.waitFor("id:mobile-settings-done");
  await app.press("text:新对话");
  await app.waitFor("id:mobile-settings-done", { state: "gone" });
  await app.waitFor("一键群发 · 多 AI 对比", { timeout: 5000 });
});


test("mobile/android Settings opens and closes the in-app WebView login view", async () => {
  const app = await open(".", { width: 412, height: 915 });
  await app.waitFor("id:mobile-send-btn");

  // Open Settings and verify login/logout buttons are present
  await app.press("id:mobile-composer-channels");
  await app.waitFor("id:mobile-settings-done");
  await app.waitFor("id:mobile-login-doubao");
  await app.waitFor("id:mobile-logout-doubao");

  // Tap 登录 on 豆包 -> opens full-screen in-app WebView login modal
  await app.press("id:mobile-login-doubao");
  await app.waitFor("id:mobile-webview-login-modal");
  const modalTexts = app.texts();
  expect(modalTexts).toContain("登录 豆包");
  expect(modalTexts).toContain("检测登录");
  expect(modalTexts).toContain("关闭");

  // Tapping 检测登录 in headless mock environment shows waiting status without crashing
  await app.press("id:mobile-login-check-btn");
  await app.waitFor("尚未检测到登录态，请先在页面完成登录", { timeout: 3000 });

  // Closing the login modal returns cleanly to the main mobile view
  await app.press("id:mobile-login-close-btn");
  await app.waitFor("id:mobile-webview-login-modal", { state: "gone" });
  await app.waitFor("id:mobile-send-btn");
});

// A 1×1 PNG, the file the test's photo picker hands the app.
const PNG_1PX = new Uint8Array([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
  0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
  0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
  0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
  0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
]);

test("mobile/android composer attaches images, removes them, and sends them with the question", async () => {
  const app = await open(".", { width: 412, height: 915 });
  await app.waitFor("id:mobile-send-btn");
  await pinMobileChannels(app, PINNED_CHANNELS);
  app.onPick(() => [{ name: "shapes.png", type: "image/png", data: PNG_1PX }]);

  // Pick one image, then take it off again.
  await app.press("id:mobile-image-button");
  await app.waitFor("id:attachment-strip");
  expect(app.picks().length).toBe(1);
  await app.press("id:attachment-remove");
  await app.waitUntil(() => app.count("id:attachment-strip") === 0);

  // Pick it again and send it with a question.
  await app.press("id:mobile-image-button");
  await app.waitFor("id:attachment-strip");
  await app.type("id:question-input", "图片里有什么");
  await app.press("id:mobile-send-btn");
  await app.waitUntil(() => app.texts().some((t) => t.includes("收到 1 张图片")), { timeout: 5000 });
  // The strip empties once the question is sent; its image shows above the bubble.
  expect(app.count("id:attachment-strip")).toBe(0);
  await app.waitFor("id:sent-images");
});

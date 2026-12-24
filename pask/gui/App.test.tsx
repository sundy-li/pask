// Headless UI tests for pask-gui via `nsh test`.
import { expect, open, test } from "nsh/test";

test("renders channel selector and toggles solo/login/theme controls", async () => {
  const app = await open(".");
  const texts = app.texts();
  expect(texts).toContain("pask");
  expect(texts).toContain("元宝");
  expect(texts).toContain("秘塔");
  expect(texts).toContain("智谱");
  expect(texts).toContain("Kimi");
  expect(texts).toContain("Kagi");
  expect(texts).toContain("ChatGPT");
  expect(texts).toContain("Gemini");
  expect(texts).toContain("豆包");
  expect(texts).toContain("Ask");

  // Toggle Solo mode using the toolbar button
  await app.press("Solo >> nth=0");
  expect(app.texts()).toContain("All Columns");
  await app.press("All Columns");
  expect(app.texts()).toContain("Solo");

  // Open Login Manager panel
  await app.press("Logins");
  expect(app.texts()).toContain("Channel Login Status (opens browser via pask login)");
  await app.press("Close");

  // Cycle theme
  await app.press("Theme: Auto");
  expect(app.texts()).toContain("Theme: Light");
  await app.press("Theme: Light");
  expect(app.texts()).toContain("Theme: Dark");
});

test("streams side-by-side answers, supports follow-up and new chat in mock mode", async () => {
  const app = await open(".");

  // Ask a question
  await app.type("id:question-input", "Rust quickselect");
  await app.press("Ask");

  // Wait for mock streaming answers to appear from selected channels
  await app.waitFor("元宝 · 回答", { timeout: 5000 });
  await app.waitFor("秘塔 · 搜索综合", { timeout: 5000 });
  expect(app.texts()).toContain("History (1)");

  // Wait for turn to finish (Stop -> Ask)
  await app.waitFor("Ask", { timeout: 5000 });

  // Send a follow-up question
  await app.type("id:question-input", "时间复杂度");
  await app.press("Ask");
  await app.waitFor("（第 2 轮追问上下文已保持）", { timeout: 5000 });
  expect(app.texts()).toContain("History (2)");

  // Reset conversation
  await app.press("New Chat");
  expect(app.texts()).toContain("元宝 · Ready");
});

// Browser-only update fixtures. The signed installer is tested separately.
async function updateUiCheck(page) {
  await page.reload();
  await page.setViewportSize({ width: 900, height: 650 });
  await page.evaluate(async () => {
    if (window.__TAURI_INTERNALS__?.metadata)
      throw new Error("Browser fixture only");
    const { useDesktopAlchemy } = await import("/src/store.ts");
    const w = useDesktopAlchemy();
    await w.setLanguage("en");
    w.desktop = true;
    const release = {
      version: "0.2.0",
      tag: "v0.2.0",
      title: "Update fixture",
      size: 1000000,
      asset_revision: "1:2:3",
      page: "https://github.com/Desktop-Alchemy/Desktop-Alchemy/releases/tag/v0.2.0",
      notes:
        "**Highlights**\n\n![Remote image](https://example.com/image.png)\n\n[Release link](https://example.com/notes)\n\n<script>alert(1)</script>",
    };
    window.updateFixture = {
      w,
      calls: [],
      set(phase, overrides = {}) {
        w.appUpdate = {
          revision: (w.appUpdate?.revision ?? 0) + 1,
          current_version: "0.1.0",
          phase,
          release,
          failure: null,
          notice: null,
          can_check: true,
          can_download: true,
          metered: false,
          downloaded: 0,
          preferences: { auto_download: true, auto_download_on_metered: false },
          ...overrides,
        };
      },
    };
    window.updateFixture.set("no_release", {
      release: null,
      can_download: false,
    });
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, args) => {
        window.updateFixture.calls.push({ command, args });
        if (command === "save_config" || command === "save_input_bindings")
          throw new Error("Fixture disk write failed");
        if (command === "open_app_update_link") return null;
        if (command === "check_app_update") return w.appUpdate;
        throw new Error(`Unexpected fixture command: ${command}`);
      },
    };
  });
  await page.getByRole("button", { name: "App settings", exact: true }).click();
  await page.getByRole("button", { name: "About", exact: true }).click();
  const updates = page.getByRole("region", { name: "Updates", exact: true });
  await updates.getByText("No stable release has been published yet").waitFor();
  await updates.getByRole("button", { name: "Check now" }).click();

  await page.evaluate(() =>
    window.updateFixture.set("downloading", { downloaded: 300000 }),
  );
  await updates.getByText("30%").waitFor();
  const indicator = page.locator(".update-indicator");
  if (await indicator.count())
    throw new Error("Automatic download interrupted with an indicator");

  await page.evaluate(() =>
    window.updateFixture.set("available", { metered: true }),
  );
  await updates
    .getByText("This connection is metered. Download when you’re ready.")
    .waitFor();
  await indicator.click();
  const details = page.getByRole("dialog", {
    name: "A new version is available!",
  });
  await details.getByText("Highlights", { exact: true }).waitFor();
  if (
    await details.locator(".release-notes img, .release-notes script").count()
  )
    throw new Error("Release notes contain remote images or raw HTML");
  await details.getByRole("link", { name: "Release link" }).click();
  await details.getByRole("button", { name: "Close dialog" }).click();
  await page.evaluate(() => window.updateFixture.set("ready"));
  await indicator.click();
  const ready = page.getByRole("dialog", { name: "Update ready to install" });
  await page.evaluate(() => {
    window.updateFixture.w.edit();
  });
  await ready.getByRole("button", { name: "Restart and install" }).click();
  await ready
    .getByText(
      "Could not save your edits. Resolve the save error before installing the update.",
    )
    .waitFor();
  const result = await page.evaluate(() =>
    window.updateFixture.calls.map(({ command }) => command),
  );
  if (
    !result.includes("open_app_update_link") ||
    result.includes("install_app_update")
  )
    throw new Error(`Unexpected update calls: ${result}`);
  await page.screenshot({
    path: "output/playwright/update-ready.png",
    animations: "disabled",
  });
  return {
    noReleaseNormal: true,
    quietDownload: true,
    notesSafe: true,
    failedSaveBlocksInstall: true,
  };
}

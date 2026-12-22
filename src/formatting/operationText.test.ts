import { describe, it, expect } from "vitest";
import { conciseFailure, failureToastText, getLastOperationText, summarizeOperationResult } from "./operationText";

describe("conciseFailure", () => {
  it.each([
    [
      "Error: This game's backup history file is missing, so it will not be backed up. Restore this file or move the game's backup folder to continue: /backups/Dr. Mario/mapping.yaml",
      "This game's backup history file is missing",
    ],
    [
      "Error: Unable to read this game's backup history, so it will not be backed up. Repair this file or move the game's backup folder to continue: /backups/Game/mapping.yaml (while parsing)",
      "Unable to read this game's backup history",
    ],
    [
      "Restore aborted: Backup file not found or not a regular file: /backups/Game/drive-0/save.dat",
      "Restore aborted: Backup file not found or not a regular file",
    ],
    [
      "Ludusavi command failed with exit code 1: Some entries failed to process; look for FAILED in the output for details. Double check",
      "Ludusavi command failed with exit code 1: Some entries failed to process",
    ],
    [
      "Error: Unable to save this game's backup history to /backups/Game/mapping.yaml (Permission denied (os error 13))",
      "Unable to save this game's backup history",
    ],
    ["No such file or directory (os error 2)", "No such file or directory (os error 2)"],
    ["Failed to connect.", "Failed to connect"],
  ])("shortens %s", (message, expected) => {
    expect(conciseFailure(message)).toBe(expected);
  });

  it("limits a message without a natural break", () => {
    const text = conciseFailure("word ".repeat(60));
    expect(text.length).toBeLessThanOrEqual(80);
    expect(text.endsWith("…")).toBe(true);
  });

  it("is used for toasts and the last operation", () => {
    const message = "Error: This game's backup history file is missing, so it will not be backed up. Restore it: /b/mapping.yaml";
    expect(summarizeOperationResult({ status: "failed", game: "Hades", message }, "Backup")).toBe(
      "Backup history file is missing"
    );
    expect(getLastOperationText("failed", null, message, "backup")).toBe(
      "Failed — This game's backup history file is missing"
    );
  });
});

describe("failureToastText", () => {
  it.each([
    [
      "Error: This game's backup history file is missing, so it will not be backed up. Restore this file: /b/mapping.yaml",
      "Backup",
      "Backup history file is missing",
    ],
    [
      "Error: Unable to read this game's backup history, so it will not be backed up. Repair this file: /b/mapping.yaml",
      "Auto-sync",
      "Backup history file is unreadable",
    ],
    [
      "Restore aborted: Backup file not found or not a regular file: /b/save.dat",
      "Restore",
      "A backup file is missing",
    ],
    [
      "Ludusavi is not available: the bundled copy could not run and the Ludusavi Flatpak was not found",
      "Refresh",
      "Ludusavi is not available",
    ],
    ["Save denied", "Backup", "Backup failed: Save denied"],
    ["Could not confirm Ludusavi exit", "Backup", "Could not confirm Ludusavi exit"],
    ["No such file or directory (os error 2)", "Backup", "Backup failed. See View Logs"],
    ["Launch gate was lost before save synchronization finished.", "Auto-sync", "Auto-sync failed. See View Logs"],
    [undefined, "Backup", "Backup failed. See View Logs"],
  ])("fits %s in a toast", (message, label, expected) => {
    expect(failureToastText(message, label)).toBe(expected);
    expect(expected.length).toBeLessThanOrEqual(36);
  });
});

describe("getLastOperationText", () => {
  it("should format backup local_current correctly", () => {
    expect(getLastOperationText("skipped", "local_current", null, "backup")).toBe("Backup skipped — local save is already current");
  });

  it("should format restore local_current correctly", () => {
    expect(getLastOperationText("skipped", "local_current", null, "restore")).toBe("Restore skipped — local save already matches backup");
  });

  it("should format exit local_current correctly", () => {
    expect(getLastOperationText("skipped", "local_current", null, "exit")).toBe("Backup skipped — local save is already current");
  });

  it("should format start local_current correctly", () => {
    expect(getLastOperationText("skipped", "local_current", null, "start")).toBe("Restore skipped — local save already matches backup");
  });

  it("should format restore no_backup correctly", () => {
    expect(getLastOperationText("skipped", "no_backup", null, "restore")).toBe("Restore skipped — no backup found");
  });

  it("should format backup operation_running correctly", () => {
    expect(getLastOperationText("skipped", "operation_running", null, "backup")).toBe("Backup skipped — another operation is running");
  });

  it("should format a cancelled restore correctly", () => {
    expect(getLastOperationText("skipped", "cancelled", null, "start")).toBe("Restore skipped — cancelled before it finished");
  });

  it("should format backward compatible null operation correctly", () => {
    expect(getLastOperationText("skipped", "local_current", null, null)).toBe("Skipped — local save is already current");
  });

  it("should format skipped with no reason correctly", () => {
    expect(getLastOperationText("skipped", null, null, "backup")).toBe("Backup skipped");
  });

  it("should not change backed_up", () => {
    expect(getLastOperationText("backed_up", null, null, "backup")).toBe("Backup complete");
  });

  it("should not change restored", () => {
    expect(getLastOperationText("restored", null, null, "restore")).toBe("Restore complete");
  });

  it("should not change failed", () => {
    expect(getLastOperationText("failed", null, "Failed to connect", "backup")).toBe("Failed — Failed to connect");
  });
});

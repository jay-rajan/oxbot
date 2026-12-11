import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FileChip } from "../screens/Chat/FileChip";
import type { DeviceBridge } from "./address";
import { downloads, savedText } from "./download";

const socket = () => ({}) as WebSocket;
const home = (over: Partial<Parameters<typeof downloads>[1]> = {}) => ({
  key: "k".repeat(64),
  as: null,
  fetch: () => Promise.reject(new Error("no fetch in this test")),
  save: () => {},
  ...over,
});

/** The chip as the chat draws it for this app. */
const chip = (device: DeviceBridge | undefined) => {
  const d = downloads(device, home()).chatFile;
  return renderToStaticMarkup(
    createElement(FileChip, {
      name: "report.pdf",
      sub: "12 KB",
      onOpen: () => {},
      onDownload: d ? () => d("assistant", 3, "f1", "report.pdf") : undefined,
    }),
  );
};

describe("Download beside a file", () => {
  it("shows on a phone app that can download", () => {
    const html = chip({ socket, openChatFile: async () => {}, downloadChatFile: async () => "downloads" });
    expect(html).toContain('aria-label="Download report.pdf"');
    expect(html).toContain("report.pdf");
  });

  it("hides on an older phone app without it, which still opens", () => {
    const html = chip({ socket, openChatFile: async () => {} });
    expect(html).not.toContain("Download");
    expect(html).toContain("<button");
    expect(downloads({ socket, openRecord: async () => {} }, home()).record).toBeNull();
  });

  it("shows on the home computer's page (no phone bridge)", () => {
    expect(chip(undefined)).toContain('aria-label="Download report.pdf"');
  });

  it("says Saved to Downloads only when it went there", async () => {
    expect(savedText("downloads")).toBe("Saved to Downloads");
    expect(savedText("files")).toBeNull();
    expect(savedText("shared")).toBeNull();
    const calls: unknown[] = [];
    const d = downloads(
      {
        socket,
        downloadRecord: async (id) => {
          calls.push(id);
          return "files";
        },
      },
      home(),
    );
    expect(await d.record?.(7, "bill.pdf")()).toBeNull();
    expect(calls).toEqual([7]);
  });

  it("fetches from the home computer with its key, and saves under the file's name", async () => {
    const asked: { url: string; init: RequestInit }[] = [];
    const saved: string[] = [];
    const d = downloads(undefined, home({
      fetch: async (url, init) => {
        asked.push({ url, init });
        return new Response("bytes");
      },
      save: (_blob, name) => saved.push(name),
    }));
    expect(await d.chatFile?.("my bot", 4, "a/b", "photo.jpg")()).toBe("Saved to Downloads");
    expect(await d.record?.(9, "bill.pdf")()).toBe("Saved to Downloads");
    expect(asked.map((a) => a.url)).toEqual(["/download/files/my%20bot/4/a%2Fb", "/download/records/9"]);
    expect(asked[0]?.init.headers).toEqual({ "X-Oxbot-Key": "k".repeat(64) });
    expect(saved).toEqual(["photo.jpg", "bill.pdf"]);
  });

  it("passes on the home computer's refusal", async () => {
    const d = downloads(undefined, home({ fetch: async () => new Response("Not yours.", { status: 403 }) }));
    await expect(d.record?.(1, "x.pdf")()).rejects.toThrow("Not yours.");
  });
});

import { recordFileName } from "./download";
describe("a record's download name", () => {
  it("is its title with its file's extension", () => {
    expect(recordFileName("Dog by the window", "74266.jpg")).toBe("Dog by the window.jpg");
    expect(recordFileName("Form 15: property/document", "scan.pdf")).toBe("Form 15 property document.pdf");
    expect(recordFileName("", "74266.jpg")).toBe("74266.jpg");
  });
});

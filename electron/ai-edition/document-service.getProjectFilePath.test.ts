import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("electron", () => ({ app: {} }));

import { DocumentService } from "./document-service";

/** A file symlink may be refused without privilege on Windows. */
async function link(target: string, at: string): Promise<boolean> {
	try {
		await fs.symlink(target, at, "file");
		return true;
	} catch (error) {
		if ((error as NodeJS.ErrnoException).code === "EPERM") return false;
		throw error;
	}
}

describe("DocumentService.getProjectFilePath", () => {
	let projectsRoot: string;
	let mediaDir: string;
	let outsideDir: string;
	let service: DocumentService;

	beforeEach(async () => {
		projectsRoot = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-doc-path-"));
		mediaDir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-doc-path-media-"));
		outsideDir = await fs.mkdtemp(path.join(os.tmpdir(), "openscreen-doc-path-out-"));
		service = new DocumentService(projectsRoot, mediaDir);
	});

	afterEach(async () => {
		await fs.rm(projectsRoot, { recursive: true, force: true });
		await fs.rm(mediaDir, { recursive: true, force: true });
		await fs.rm(outsideDir, { recursive: true, force: true });
	});

	it("returns the .openscreen path for an existing project", async () => {
		const doc = await service.createProject("Demo");
		const expected = path.join(projectsRoot, `${doc.project.id}.openscreen`);
		expect(await service.getProjectFilePath(doc.project.id)).toBe(expected);
	});

	it("falls back to the legacy .axcut path when only that file exists", async () => {
		const projectId = "proj_legacy";
		const legacyPath = path.join(projectsRoot, `${projectId}.axcut`);
		await fs.writeFile(legacyPath, "{}");
		expect(await service.getProjectFilePath(projectId)).toBe(legacyPath);
	});

	it("returns null for missing files and invalid or traversal IDs", async () => {
		expect(await service.getProjectFilePath("proj_missing")).toBeNull();
		expect(await service.getProjectFilePath("")).toBeNull();
		expect(await service.getProjectFilePath("../escape")).toBeNull();
		expect(await service.getProjectFilePath("nested/id")).toBeNull();
	});

	it("refuses a symlink inside projectsRoot pointing outside", async () => {
		const outsideFile = path.join(outsideDir, "secret.openscreen");
		await fs.writeFile(outsideFile, "{}");
		const projectId = "proj_link";
		const linkPath = path.join(projectsRoot, `${projectId}.openscreen`);
		if (!(await link(outsideFile, linkPath))) return;
		expect(await service.getProjectFilePath(projectId)).toBeNull();
	});
});

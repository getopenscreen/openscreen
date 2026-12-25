// The project the import queue created, so a queued selection that started with
// no project can follow it without treating a user-opened project as its target.
let importCreatedProjectId: string | null = null;

export function markImportCreatedProject(projectId: string): void {
	importCreatedProjectId = projectId;
}

export function clearImportCreatedProject(): void {
	importCreatedProjectId = null;
}

export function getImportCreatedProjectId(): string | null {
	return importCreatedProjectId;
}

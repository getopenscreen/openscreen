import { createContext, type ReactNode, useContext } from "react";
import { useStore } from "zustand";
import type { EditorSession, EditorSnapshot } from "./EditorSession";

const EditorSessionContext = createContext<EditorSession | null>(null);

export function EditorSessionProvider({
	session,
	children,
}: {
	session: EditorSession;
	children: ReactNode;
}) {
	return <EditorSessionContext.Provider value={session}>{children}</EditorSessionContext.Provider>;
}

/** The session of the editor the component is part of. */
export function useEditorSession(): EditorSession {
	const session = useContext(EditorSessionContext);
	if (!session) throw new Error("useEditorSession must be used within <EditorSessionProvider>");
	return session;
}

/** Reads part of the editor's state and renders again when that part changes. */
export function useEditor<T>(selector: (snapshot: EditorSnapshot) => T): T {
	return useStore(useEditorSession().store, selector);
}

import { useScopedT } from "@/contexts/I18nContext";
import { useEditor } from "../session/sessionStore";
import styles from "./EditorShell.module.css";

export function StatusBar() {
	const t = useScopedT("imageEditor");
	const unsaved = useEditor((snapshot) => snapshot.history.present !== snapshot.savedState);
	const message = useEditor((snapshot) => snapshot.message);
	const error = useEditor((snapshot) => snapshot.error);
	const width = useEditor((snapshot) => snapshot.history.present.width);
	const height = useEditor((snapshot) => snapshot.history.present.height);
	const percent = useEditor((snapshot) => Math.round(snapshot.zoom * 100));

	return (
		<footer className={styles.statusBar}>
			<span className={unsaved ? styles.unsaved : undefined}>
				{unsaved ? t("status.unsaved") : t("status.saved")}
			</span>
			<span role={error ? "alert" : "status"} className={error ? styles.error : undefined}>
				{error || message}
			</span>
			<span>{t("status.size", { width, height })}</span>
			<span>{t("zoom.percent", { percent })}</span>
		</footer>
	);
}

import Translate from "@docusaurus/Translate";
import { createContext, useContext } from "react";

// The shared navbar only offers the news dialog when the homepage supplies it.
export const OpenNews = createContext<(() => void) | null>(null);

export function NewsLink({ mobile, onClick }: { mobile?: boolean; onClick?: () => void }) {
	const open = useContext(OpenNews);
	if (!open) return null;
	const link = (
		<button
			type="button"
			className={mobile ? "menu__link home-news-link" : "navbar__item navbar__link home-news-link"}
			aria-haspopup="dialog"
			onClick={(event) => {
				onClick?.();
				// Closing the drawer hides its original button. Make the visible
				// menu button the dialog's focus return point on narrow screens.
				if (mobile) {
					event.currentTarget
						.closest(".navbar")
						?.querySelector<HTMLButtonElement>(".navbar__toggle")
						?.focus({ preventScroll: true });
				}
				open();
			}}
		>
			<Translate id="home.news.link">What’s new in v3</Translate>
		</button>
	);
	return mobile ? <li className="menu__list-item">{link}</li> : link;
}

.PHONY: preflight format-draft assess prepare review
export PROJECT BASE FPS OUT ASSESSMENT VIDEO PREPARED DECISIONS V10_REVIEW PRIOR_ASSESSMENT ENDPOINT MODEL CACHE FORMAT
preflight:
	cargo run --locked --offline --no-default-features --example final_review -- preflight "$$PROJECT" "$$BASE" "$$FPS" "$$VIDEO" "$$ENDPOINT" "$$MODEL" "$$OUT" "$$CACHE" "$${FORMAT:-1}"
format-draft:
	cargo run --locked --offline --no-default-features --example final_review -- format "$$PROJECT" "$$OUT"
assess:
	cargo run --locked --offline --no-default-features --example final_review -- assess "$$PROJECT" "$$OUT" "$$ENDPOINT" "$$MODEL" "$$CACHE"
prepare:
	cargo run --locked --offline --no-default-features --example final_review -- prepare "$$PROJECT" "$$BASE" "$$FPS" "$$OUT" "$${ASSESSMENT:--}" "$${VIDEO:--}" "$${V10_REVIEW:--}" "$${PRIOR_ASSESSMENT:--}"
review:
	cargo run --locked --offline --no-default-features --example final_review -- release "$$PREPARED" "$$DECISIONS" "$$OUT" "$$VIDEO"

.PHONY: screen-cards
screen-cards:
	@if [ "$$SCREEN_CARDS" = 1 ]; then python3 scripts/screen_cards.py "$$VIDEO" "$$BASE" "$$OUT" "$$ENDPOINT" "$$MODEL" "$$CACHE"; else echo '畫面字卡辨識已關閉'; fi

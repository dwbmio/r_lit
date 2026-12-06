import { For, createSignal } from 'solid-js';
import { UI, pick, type Locale } from '@/data/i18n';
import { FLAGSHIP_INSTALL_SLUGS, R2_BASE } from '@/data/tools';

interface Props {
  locale: Locale;
}

export default function QuickInstall(props: Props) {
  const [selected, setSelected] = createSignal<string>(FLAGSHIP_INSTALL_SLUGS[0]);
  const [copied, setCopied] = createSignal(false);

  const command = () => `curl -fsSL ${R2_BASE}/${selected()}/install.sh | bash`;

  const copyCommand = async () => {
    try {
      await navigator.clipboard.writeText(command());
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      // Fallback ignored gracefully
    }
  };

  return (
    <div class="quick-install">
      <div class="qi-top">
        <span class="qi-label">{pick(UI.quickInstall.label, props.locale)}</span>
        <span class="qi-platforms">{pick(UI.quickInstall.platforms, props.locale)}</span>
      </div>

      <div class="qi-chips" role="group" aria-label="Select tool to install">
        <For each={FLAGSHIP_INSTALL_SLUGS}>
          {(slug) => (
            <button
              type="button"
              class={`qi-chip ${selected() === slug ? 'active' : ''}`}
              onClick={() => {
                setSelected(slug);
                setCopied(false);
              }}
            >
              {slug}
            </button>
          )}
        </For>
      </div>

      <div class="qi-cmd-row">
        <span class="qi-prompt" aria-hidden="true">$</span>
        <code class="qi-code">{command()}</code>
        <button
          type="button"
          class={`copy-btn ${copied() ? 'copied' : ''}`}
          onClick={copyCommand}
        >
          {copied() ? pick(UI.quickInstall.copied, props.locale) : pick(UI.quickInstall.copy, props.locale)}
        </button>
      </div>
    </div>
  );
}

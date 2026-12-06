import { createSignal } from 'solid-js';
import { UI, pick, type Locale } from '@/data/i18n';

interface Props {
  code: string;
  locale: Locale;
}

export default function CopyCode(props: Props) {
  const [copied, setCopied] = createSignal(false);

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(props.code);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      // Ignore clipboard failure
    }
  };

  return (
    <div class="tool-cmd">
      <span class="qi-prompt" aria-hidden="true">$</span>
      <code>{props.code}</code>
      <button
        type="button"
        class={`copy-btn ${copied() ? 'copied' : ''}`}
        onClick={handleCopy}
      >
        {copied() ? pick(UI.quickInstall.copied, props.locale) : pick(UI.quickInstall.copy, props.locale)}
      </button>
    </div>
  );
}

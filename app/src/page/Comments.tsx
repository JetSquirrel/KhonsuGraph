/**
 * Review threads on a block: the comment button in its corner and the card it opens — the block quoted at
 * the top, the threads already on it, and a box to write in. The shape of a comment in a document
 * editor, floating over the page rather than taking the block's place.
 *
 * The card holds only what is being written; the threads are the page's, read from the comments
 * file beside the spec, so a reply an agent writes shows up here while the card is open.
 */
import { keymap, Scroll, Text, View, type JSX } from "nsh";
import { Button as BaseButton, Input } from "nsh/base";
import { Check, MessageSquare, SquareTerminal, UserRound, X } from "nsh-icon-lucide";
import { tr, trf } from "../i18n";
import { Button, Icon, IconButton, Popover, Tooltip } from "../ui";
import type { Comment, PageStore, Block, Thread } from "./store";

/** How wide the card is: room for a sentence a line, as a margin comment has. */
const CARD_WIDTH = 340;
/** The thread list scrolls past this, so a long discussion never pushes the box off the screen. */
const THREADS_MAX_HEIGHT = 300;

/** The comment button and the card it opens: a speech bubble, with the count of open threads beside it once there are any. */
export function CommentButton(props: { store: PageStore; block: Block }): JSX.Element {
  const store = props.store;
  const name = () => props.block.name;
  const open = () => store.openOn(name());
  return (
    <Popover
      open={store.commentOpen() === name()}
      onOpenChange={(on) => store.commentOpen.set(on ? name() : null)}
      placement="bottom"
      align="end"
      width={CARD_WIDTH + 26}
      testID={`page-comment-card-${name()}`}
      trigger={
        <BaseButton
          testID={`page-comments-${name()}`}
          accessibilityLabel={tr("page.comments.show_tooltip")}
          tooltip={<Tooltip text={tr("page.comments.show_tooltip")} />}
          class={`h-7 flex-row items-center justify-center gap-1 rounded-md px-1.5 hover:bg-accent ${open() > 0 ? "border border-border bg-background" : "bg-background"}`}
        >
          <Icon name={MessageSquare} size={14} />
          <If when={open() > 0}>
            <Text class="text-xs font-medium text-foreground tabular-nums">{String(open())}</Text>
          </If>
        </BaseButton>
      }
    >
      <CommentCard store={store} block={props.block} />
    </Popover>
  );
}

function CommentCard(props: { store: PageStore; block: Block }) {
  const store = props.store;
  const name = props.block.name;
  const draft = store.draftOf(name);
  const threads = () => store.threadsOn(name);
  /** The thread being answered, unless it has been deleted from the file meanwhile. */
  const replying = () => {
    const id = draft.replying();
    return id !== null && threads().some((t) => t.id === id) ? id : null;
  };

  async function post() {
    const text = draft.text().trim();
    if (text === "") return;
    if (await store.postComment(name, replying(), text)) {
      draft.replying.set(null);
      draft.text.set("");
    }
  }

  function close() {
    draft.replying.set(null);
    draft.text.set("");
    store.commentOpen.set(null);
  }

  // ⌘↵ / Ctrl+↵ posts while the box has the focus; a plain Enter is a new line, as in any multi-line
  // comment box.
  let unbind: (() => void) | undefined;
  const bind = () => (unbind ??= keymap.bind("mod+enter", () => void post(), { overFocused: true, when: "always" }));
  const release = () => {
    unbind?.();
    unbind = undefined;
  };

  return (
    <View class="gap-2.5" style={{ width: CARD_WIDTH }}>
      {/* The quoted block: what the comments are about. */}
      <View class="flex-row items-center gap-2">
        <View class="h-4 w-0.5 rounded-full bg-warning" />
        <Text class="flex-1 text-sm text-muted-foreground line-clamp-1">{props.block.title || name}</Text>
      </View>
      <If when={threads().length > 0}>
        <Scroll style={{ maxHeight: THREADS_MAX_HEIGHT }} class="-mx-2">
          <View class="gap-1">
            <Each of={threads()} key={(thread) => thread.id}>
              {(thread) => <ThreadView store={store} thread={thread()} picked={replying() === thread().id} onReply={() => draft.replying.set(thread().id)} />}
            </Each>
          </View>
        </Scroll>
        <View class="h-px bg-border" />
      </If>
      <If when={store.commentsError()}>
        {(error) => (
          <Text class="text-xs text-destructive" testID="page-comments-error">
            {error()}
          </Text>
        )}
      </If>
      <If when={replying()}>
        {(id) => (
          <View class="flex-row items-center gap-1">
            <Text class="text-xs text-muted-foreground">{trf("page.comments.replying", id())}</Text>
            <IconButton size="sm" icon={X} label={tr("page.comments.cancel")} onPress={() => draft.replying.set(null)} testID="page-comment-reply-cancel" />
          </View>
        )}
      </If>
      <Input
        multiline
        autoFocus
        value={draft.text()}
        onChange={(e) => draft.text.set(e.value)}
        onFocus={bind}
        onBlur={release}
        placeholder={tr("page.comments.placeholder")}
        accessibilityLabel={tr("page.comments.placeholder")}
        testID="page-comment-input"
        class="min-h-16 max-h-40 rounded-(--radius) border border-input bg-background px-2 py-1.5 text-sm text-foreground placeholder:text-muted-foreground focus:border-ring"
      />
      {/* Just the two buttons: the shortcut is on the send button's tooltip. */}
      <View class="flex-row items-center justify-end gap-2">
        <Button size="sm" variant="ghost" label={tr("page.comments.cancel")} onPress={close} testID="page-comment-cancel" />
        <View tooltip={<Tooltip text={tr("page.comments.shortcut")} />}>
          <Button
            size="sm"
            variant="primary"
            label={tr(replying() ? "page.comments.reply" : "page.comments.send")}
            onPress={() => void post()}
            testID="page-comment-post"
          />
        </View>
      </View>
    </View>
  );
}

function ThreadView(props: { store: PageStore; thread: Thread; picked: boolean; onReply: () => void }) {
  const resolved = () => props.thread.resolved;
  return (
    <View class={`gap-2 rounded-(--radius) p-2 ${props.picked ? "bg-accent" : ""} ${resolved() ? "opacity-55" : ""}`} testID={`page-thread-${props.thread.id}`}>
      <Each of={props.thread.comments} key="index">
        {(comment) => <CommentView comment={comment()} />}
      </Each>
      <View class="flex-row items-center gap-0.5 pl-5">
        <Text class="flex-1 text-xs text-muted-foreground">{resolved() ? tr("page.comments.resolved") : ""}</Text>
        <Button size="sm" variant="ghost" label={tr("page.comments.reply")} onPress={props.onReply} testID={`page-comment-reply-${props.thread.id}`} />
        <Button
          size="sm"
          variant="ghost"
          icon={resolved() ? undefined : Check}
          label={tr(resolved() ? "page.comments.reopen" : "page.comments.resolve")}
          onPress={() => void props.store.setResolved(props.thread.id, !resolved())}
          testID={`page-comment-resolve-${props.thread.id}`}
        />
      </View>
    </View>
  );
}

function CommentView(props: { comment: Comment }) {
  const agent = () => props.comment.author === "agent";
  // An agent by its own name, when its comment carries one.
  const who = () => (agent() ? (props.comment.name ?? tr("page.comments.agent")) : tr("page.comments.you"));
  // `2026-10-10T14:03:00+08:00` reads as `10-10 14:03`.
  const at = () => (props.comment.at.length >= 16 ? props.comment.at.slice(5, 16) : props.comment.at).replace("T", " ");
  return (
    <View class="gap-0.5">
      <View class="flex-row items-center gap-1.5">
        <View class="h-4 w-4 items-center justify-center rounded-full bg-secondary">
          <Icon name={agent() ? SquareTerminal : UserRound} size={10} tone={agent() ? "primary" : "muted-foreground"} />
        </View>
        <Text class="text-xs font-semibold text-foreground">{who()}</Text>
        <Text class="text-xs text-muted-foreground">{at()}</Text>
      </View>
      <Text class="pl-[22px] text-sm text-foreground">
        {props.comment.text}
      </Text>
    </View>
  );
}

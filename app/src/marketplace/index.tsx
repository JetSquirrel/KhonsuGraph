/**
 * The plugin marketplace: what the known marketplaces offer, installing or updating a plugin from one, and
 * adding a marketplace by its address.
 *
 * Installing downloads and checks a package and runs nothing of it. The plugin then goes through the same
 * approval dialog as one installed from a folder, before its form opens.
 */
import { Scroll, signal, Text, View, type JSX } from "nsh";
import { tr, trf } from "../i18n";
import { call, type NativeError } from "../native";
import { toast, toastError } from "../store/app";
import { Button, Dialog, Spinner, TextField } from "../ui";
import { beginConfigure, configurePlugin, installPlugin, PICKS_EITHER } from "../sources/flow";
import { permissionLines, type Permissions, type Plugin } from "../sources/model";
import { Menu } from "nsh/desktop";

/** A marketplace the window knows. */
interface Marketplace {
  name: string;
  /** Where its index is read from. */
  location: string;
}

/** One plugin a marketplace offers. */
export interface Listing {
  marketplace: string;
  id: string;
  name?: string;
  version: string;
  description?: string;
  permissions?: Permissions;
  /** The target of the package for this computer; `null` when it has none. */
  target: string | null;
  /** The version installed, if any. */
  installed: string | null;
  /** Whether the installed version is older than the listed one. */
  update: boolean;
}

/** A marketplace whose index could not be read. */
interface Unreachable {
  marketplace: string;
  location: string;
  message: string;
}

interface Loaded {
  marketplaces: Marketplace[];
  listings: Listing[];
  unreachable: Unreachable[];
  error?: string;
}

const open = signal(false);
const loading = signal(false);
const marketplaces = signal<Marketplace[]>([]);
const listings = signal<Listing[]>([]);
const unreachable = signal<Unreachable[]>([]);
/** The plugin being downloaded, or `+` while a marketplace is being added. */
const busy = signal<string | null>(null);
const message = signal<{ ok: boolean; text: string } | null>(null);
const location = signal("");

const close = () => open.set(false);
const words = (error: unknown) => (error as NativeError).message;

/** Reads every marketplace's index, off the UI thread: it is the network. */
async function load() {
  loading.set(true);
  try {
    const read = await call<Loaded>("market.load");
    marketplaces.set(read.marketplaces);
    listings.set(read.listings);
    unreachable.set(read.unreachable);
    if (read.error !== undefined) message.set({ ok: false, text: read.error });
  } catch (error) {
    message.set({ ok: false, text: words(error) });
  }
  loading.set(false);
}

/** Opens the marketplace and starts reading what it offers. */
export function openMarketplace(): void {
  marketplaces.set([]);
  listings.set([]);
  unreachable.set([]);
  busy.set(null);
  message.set(null);
  location.set("");
  open.set(true);
  void load();
}

/**
 * Downloads and installs one listing. A newly installed plugin goes on to its approval and its form; an
 * updated one is only reported.
 */
async function install(listing: Listing) {
  if (busy() !== null) return;
  const update = listing.installed !== null;
  busy.set(listing.id);
  message.set(null);
  try {
    const plugin = await call<Plugin>("market.install", { spec: `${listing.id}@${listing.marketplace}` });
    busy.set(null);
    if (update) {
      message.set({ ok: true, text: trf("marketplace.updated", plugin.name, plugin.version) });
      void load();
    } else {
      close();
      toast(trf("plugins.installed", plugin.name, plugin.version));
      beginConfigure(plugin, null);
    }
  } catch (error) {
    busy.set(null);
    message.set({ ok: false, text: words(error) });
  }
}

/** Goes on to a source with a plugin that is already installed. */
async function addSource(id: string) {
  try {
    await configurePlugin(id);
    close();
  } catch (error) {
    message.set({ ok: false, text: words(error) });
  }
}

async function addMarketplace() {
  const given = location().trim();
  if (given === "" || busy() !== null) return;
  busy.set("+");
  message.set(null);
  try {
    const added = await call<{ name: string; plugins: number }>("market.add", { location: given });
    busy.set(null);
    message.set({ ok: true, text: trf("marketplace.added", added.name, added.plugins) });
    location.set("");
    void load();
  } catch (error) {
    busy.set(null);
    message.set({ ok: false, text: words(error) });
  }
}

async function removeMarketplace(name: string) {
  try {
    await call("market.remove", { name });
    void load();
  } catch (error) {
    toastError(words(error));
  }
}

/** Leaves the marketplace for a plugin on this computer: a folder holding `khonsu-plugin.json`, or a `.zip` of one. */
function installFromDisk() {
  close();
  if (PICKS_EITHER) {
    void installPlugin();
    return;
  }
  void Menu.popup([
    { label: tr("sources.install_folder"), onSelect: () => void installPlugin("folder") },
    { label: tr("sources.install_zip"), onSelect: () => void installPlugin("file") },
  ]);
}

function ListingRow(props: { listing: Listing }) {
  const l = () => props.listing;
  return (
    <View class="flex-row items-start gap-3 rounded-lg border border-border p-3" testID={`listing-${l().id}`}>
      <View class="min-w-0 flex-1 gap-1">
        <View class="flex-row flex-wrap items-center gap-2">
          <Text class="text-sm font-semibold text-foreground">{l().name || l().id}</Text>
          <Text class="text-xs text-muted-foreground">{l().version}</Text>
          <View class="rounded-sm bg-secondary px-1">
            <Text class="text-xs text-secondary-foreground">{l().marketplace}</Text>
          </View>
          <If when={l().installed}>{(version) => <Text class="text-xs text-success">{trf("marketplace.installed", version())}</Text>}</If>
        </View>
        <If when={l().description}>
          <Text class="text-xs text-muted-foreground">{l().description}</Text>
        </If>
        <Text class="text-xs text-muted-foreground">{`${tr("permissions.declared")}: ${permissionLines(l().permissions).join("; ")}`}</Text>
      </View>
      <If
        when={l().target !== null}
        else={
          <Text class="text-xs text-warning" testID={`listing-none-${l().id}`}>
            {tr("marketplace.no_package")}
          </Text>
        }
      >
        <If
          when={l().installed !== null && !l().update}
          else={
            <View class="flex-row items-center gap-2">
              <If when={busy() === l().id}>
                <Spinner />
              </If>
              <Button
                size="sm"
                variant="primary"
                disabled={busy() !== null}
                label={l().installed !== null ? trf("marketplace.update", l().version) : tr("marketplace.install")}
                onPress={() => void install(l())}
                testID={`listing-install-${l().id}`}
              />
            </View>
          }
        >
          <Button size="sm" variant="outline" label={tr("sources.add")} onPress={() => void addSource(l().id)} testID={`listing-use-${l().id}`} />
        </If>
      </If>
    </View>
  );
}

/** The marketplace's dialog; mounted once by the window. */
export function MarketplaceHost(): JSX.Element {
  return (
    <If when={open()}>
      <Dialog
        open
        onClose={close}
        title={tr("marketplace.title")}
        width={680}
        testID="marketplace"
        footer={
          <>
            <Button variant="outline" label={tr("plugins.install")} onPress={installFromDisk} testID="marketplace-install-plugin" />
            <View class="flex-1" />
            <Button variant="outline" label={tr("common.close")} onPress={close} testID="marketplace-close" />
          </>
        }
      >
        <Scroll class="shrink" style={{ maxHeight: 560 }}>
          <View class="gap-2 pb-1 pr-2">
            <Text class="text-sm text-muted-foreground">{tr("marketplace.body")}</Text>
            <If when={loading()}>
              <View class="flex-row items-center gap-2" testID="marketplace-loading">
                <Spinner />
                <Text class="text-sm text-foreground">{tr("marketplace.loading")}</Text>
              </View>
            </If>
            <If when={!loading() && listings().length === 0 && unreachable().length === 0}>
              <Text class="text-sm text-muted-foreground" testID="marketplace-empty">
                {tr("marketplace.empty")}
              </Text>
            </If>
            <Each of={listings()} key={(listing) => `${listing.marketplace}/${listing.id}`}>
              {(listing) => <ListingRow listing={listing()} />}
            </Each>
            <Each of={unreachable()} key={(u) => u.marketplace}>
              {(u) => (
                <View class="rounded-md bg-warning/10 p-2" testID={`marketplace-unreachable-${u().marketplace}`}>
                  <Text class="text-xs text-warning select-text">{trf("marketplace.unreachable", u().marketplace, u().message)}</Text>
                </View>
              )}
            </Each>
            <If when={message()}>
              {(m) => (
                <View class={`rounded-md p-2 ${m().ok ? "bg-success/10" : "bg-destructive/10"}`} testID={m().ok ? "marketplace-message-ok" : "marketplace-message-error"}>
                  <Text class={`text-sm select-text ${m().ok ? "text-success" : "text-destructive"}`}>{m().text}</Text>
                </View>
              )}
            </If>
            <Text class="pt-2 text-xs text-muted-foreground">{tr("marketplace.sources")}</Text>
            <Each of={marketplaces()} key={(m) => m.name}>
              {(m) => (
                <View class="flex-row items-center gap-1">
                  <Text class="min-w-0 flex-1 font-mono text-xs text-muted-foreground line-clamp-1">{`${m().name} — ${m().location}`}</Text>
                  <Button size="sm" variant="ghost" label={tr("marketplace.remove")} onPress={() => void removeMarketplace(m().name)} testID={`marketplace-remove-${m().name}`} />
                </View>
              )}
            </Each>
            <View class="flex-row items-center gap-1">
              <TextField
                class="flex-1"
                size="sm"
                verbatim
                value={location()}
                onChange={location.set}
                onSubmit={() => void addMarketplace()}
                placeholder={tr("marketplace.add_placeholder")}
                accessibilityLabel={tr("marketplace.add")}
                testID="marketplace-location"
              />
              <If when={busy() === "+"}>
                <Spinner />
              </If>
              <Button size="sm" variant="outline" disabled={busy() !== null} label={tr("marketplace.add")} onPress={() => void addMarketplace()} testID="marketplace-add" />
            </View>
          </View>
        </Scroll>
      </Dialog>
    </If>
  );
}

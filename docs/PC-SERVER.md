# Hosting a server

`voxide-server` plays a world that up to 8 people can join over a network. Anyone can run one. It needs
the game's `assets` folder next to it, as the game does, and no window.

    voxide-server --world OURTOWN

It shows the port and a password it has made up. Give both to your friends, with your address.

| Option | What it does |
|---|---|
| `--world NAME` | The world to play, up to 8 letters. It is made if there is none. |
| `--worlds DIR` | Where worlds are kept. Its own folder, `server-worlds`, unless you say otherwise. |
| `--players N` | How many may play at once: 1 to 8, and 8 if you do not say. |
| `--password TEXT` | Your own password. Without it the server makes a new one each time it starts. |
| `--open` | No password: whoever finds the server can play. |
| `--port N` | 24640 unless you say otherwise. |
| `--distance N` | How far the world is loaded around each player, 8 to 64 blocks (32). |
| `--owner NAME` | Who gets the character of a world you played alone. |
| `--save-every MIN` | Minutes between saves (5). It also saves when somebody joins or leaves. |
| `--seed N`, `--flat`, `--sky`, `--classic` | For a new world. |

While it runs you can type `list`, `kick NAME`, `say TEXT`, `save` and `stop`. Ctrl-C also saves and stops.

**To play a world of yours**, copy its folder from `worlds` to `server-worlds` and start the server with
its name. The server never touches the original. Add `--owner` with your player name to keep your things.

**For friends outside your home**, open the port (TCP 24640) in your router and send it to the computer that
runs the server. On the same network its local address is enough.

**Joining**: SERVERS on the title. Everyone needs exactly the same version of the game as the server.

## What to know

- When somebody joins or leaves, everyone sees a short loading screen: all start again from the same save.
  Water, sand and creatures go on from there. The world stands still while nobody is in it.
- A player is a name. Whoever has the password and types a friend's name, while that friend is away, plays
  as them. Give the password to people you trust.
- The password itself is never sent, but the rest is not encrypted, chat included.
- START opens a small menu with the players and LEAVE SERVER. T is for talking.
- The jukebox, cheats and settings are out of reach while playing online; set things up on the title first.

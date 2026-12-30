# Review of 60d4565: nested sends during backward paging

The reader visits each block in forward order, but loads blocks newest first.
`data::Rollout::earlier` can concatenate multiple such blocks for one page.
`Actions::process` folds a `communication_update` only into its own block.
`display::grouped` keeps an orphan update as a visible message; initial history
and prepend do not pass it through the live `display::append` path.

For one send, `[call] | [MCP, output]` therefore produced two displayed cards
even though the previous parser test saw only one non-update and one distinct
ID. In the older block, an exact receipt match now consumes the corresponding
literal without emitting another row. A mixed script still yields its action.
In `[call, MCP1, MCP2] | [output]` a previously unknown receipt did not reserve
its literal: two sends to one target could update the same card. Each receipt
now consumes at most one literal. Match known events first and check the
destination app, sender, recipient, delivery UUID and body. Equal text alone
is insufficient to join historical deliveries.

## One caller change for the reverse runtime order

At `rust-preview/native-ui/src/actions.rs:2133` in the non-imported branch of
`Actions::process`, apply this single line when integrating. That file is
outside the worker's write scope.

```diff
-            self.communications.process(record)
+            self.communications.process_in_block(record, rows)
```

This enables `[call, output] | [MCP]`. The older block has already buffered
the placeholder by the time its output proves a newer MCP owns that receipt.
The parser needs the block to remove that exact unconfirmed outbound row.
Without the caller change, this ordering can still duplicate the card.
The isolated `outer_result_before_mcp_withdraws_only_a_proven_local_placeholder`
fixture exercises the hook and a control with a different receipt.

## Bounds and coverage

- Keep at most 1,024 compact delivery references and 1,024 outstanding receipt
  keys across up to 512 outputs (64 per output). FIFO eviction preserves the
  adjacent block. Cache accounting includes vector/deque capacities. Completed
  receipts, yielded calls and stdout deduplication no longer keep full bodies.
- Pending messages retain the literal for live updates, capped at 512 calls
  and 8 MiB of entries. Beyond a retention limit or without a verifiable
  receipt, exact cross-page association is not guaranteed. Do not suppress an
  independent send solely because its text matches.
- The synthetic actions/display test enumerates 40 block partitions and
  receipt orders, including identical sends and mixed commands. Other tests
  cover direct versus wrapped sends, explicit wrapper IDs, replay, the block
  hook and cache limits. Run them serially in the lead's isolated test
  environment. No compiler, application or real transcript was used here.

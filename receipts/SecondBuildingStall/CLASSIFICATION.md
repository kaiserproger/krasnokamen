# Seed-24 second-building failure classification

Verdict: a new provisional Storage L1 worksite-stall row is warranted; the artifact does not yet establish the root cause.

`second_building` excludes houses (`tools/harness/backends/civilization_seed_qa.py:1434-1452`). The failed run's only new certified building was house 4294967311 at tick 42,000. The relevant non-house project is Storage L1 at [96,66,-158].

- Storage stayed Prepared 0/139 from sprint 66,000 through 81,000, then was cancelled.
- At the stall its builder carried 50 cobblestone, stood at [108.65,71,-200.5], had navigation target [102,69,-159], and navigation_failed=false. Planned next cell: [96,66,-150].
- Recovery released the builder; the next window reported no_builder and preparation_cancelled.
- Do not transfer the second house's navigation=None evidence to Storage: Storage had a navigation target. The artifact does not show why arrival failed.

Evidence: `.analysis/validation/20261201T111347-civilization-seed-qa-1hz5y5ls/server.log:1338,1378`; `civilization-seed-qa/scenario.json:1718062-1718098,2010066-2010102`.

Existing forestry-staffing, basin, road-recovery, wall-stand, unbound-project and stocked-container rows do not establish this mechanism. The road recovery operated; this Storage had a builder and was cancelled.

Focused next step: inspect the retained world around the planned cell and route, then measure stand selection, path progress and replacement-builder assignment over one bounded work shift before reducing the demonstrated mechanism to a fixture.

# Reviewing a DSC schema change with a model

Use this card when the model asks to move to the next step.
You do not need to know the answer in advance.
Ask for the piece of evidence that would change your decision, not a second summary of all the
tests.

## Before work starts

- Which DSC revision defines the behavior, and which schema sources are we starting from?
  They need not be the same revision.
- What are we doing now: reviewing, editing validation, editing documentation, or publishing?
  Name the files or release folder in scope and where work must stop.

## When the model says a rule is correct

- Ask to see one complete example from the target revision before anyone changes it.
  What do the baseline and proposed schemas each accept?
  If the example was constructed rather than shipped or captured, label it as such.
- Change just the disputed value. Does the neighboring case pass?
  If a case fails, ask for the property path and rule that rejected it.
  A failure elsewhere does not test the claim.
- If the same field crosses a boundary, follow it once:
  what may an author omit, what does an executable write, and what does the CLI return?
  Ask what was actually run and what was inferred from source.
  If the schema accepts a record the producer cannot emit, ask whether that broader contract is
  intentional.

## At the review stop

- Which unexpected results are new defects, inherited differences, or unresolved decisions?
  If the model and a real fixture disagree, keep the original fixture and investigate the
  difference.
- Which previously accepted input does this change reject, and who authorized withdrawing support
  for it?
  Ask for the same input against the baseline and the proposal.
  A rejection by the target executable shows what it does, not who approved the compatibility
  change.
- For a release, what changes because this version can now be selected, even if an existing data
  shape is unchanged?
  Editing sources is not approval to publish a release or move an alias.

## Choose a response

Approve a supported change within your authority, request a specific check, or refer a compatibility
choice to a maintainer.
For example: “I approve **[this action]** on **[these paths]**. Stop before **[the next action]**.”
If you are not ready to approve: “I need **[this evidence or decision]** because it would
distinguish **[these alternatives]**.”

See the [schema update workflow](../.github/skills/update-schemas/SKILL.md) for the technical steps
and review stops.

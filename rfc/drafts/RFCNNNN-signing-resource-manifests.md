---
RFC:          RFCNNNN # WG will set the number after submission
Author:       "@SteveL-MSFT"
Sponsor:      "@SteveL-MSFT"
Status:       Draft
SupercededBy: null
Version:      1.0
Area:         Resource security
CommentsDue:  2027-01-08
---

# Signing DSC Resource Manifests and Verifying Implementation Trust

This RFC proposes configurable verification of DSC resource manifests and the implementations
they invoke. Administrators can require trusted manifests, trusted executable signatures, both
with an authenticated implementation binding, or neither. The default preserves existing behavior.

The cross-platform signature format is [Notary Project][notary-signatures], including detached
blob signatures for local files and signatures on OCI artifacts for distribution. On Windows,
DSC additionally verifies Authenticode and catalog signatures using operating system trust APIs.
The design distinguishes integrity, publisher authorization, and operating system trust; none
alone implies that code is safe.

All settings, manifest fields, diagnostics, and integration behavior below are proposals. This
RFC does not implement them or introduce a signing command in the DSC CLI.

## Motivation

> As a DSC administrator,
> I want policy-enforced trust requirements for manifests and implementations,
> so that modifying a resource or substituting its executable cannot silently bypass my policy.

> As a resource publisher,
> I want to authenticate the manifest and the implementation files I distribute,
> so that consumers can verify my release independently of the download location.

> As an author of a resource implemented in an interpreted language,
> I want to authenticate my scripts without pinning a third-party interpreter's exact version,
> so that interpreter servicing and signing-certificate rotation do not break my resource.

A trusted manifest that names an unchecked executable does not authenticate the resulting
execution. Conversely, a trusted interpreter can execute an attacker-controlled script, and an
OS-trusted executable can receive unsafe arguments from an unsigned manifest. Policy must make
these different assurances explicit.

Leaf-certificate thumbprints are unsuitable as the only publisher identity. Artifact-signing
services can rotate leaf certificates frequently. Trusting their shared root alone is also
insufficient: an unrelated customer can obtain a certificate under the same root.

The existing [resource artifact distribution RFC][distribution-rfc] verifies OCI digests but
explicitly does not establish publisher trust. This proposal adds authentication without treating
registry credentials, manifest author strings, or cache metadata as trust evidence.

## Proposed experience

### Selecting an enforcement mode

The proposed `resourceTrust.mode` setting has four values:

| Mode | Trusted manifest required | Trusted executable signature required | Authenticated implementation binding required |
|---|---|---|---|
| `none` | No | No | No |
| `manifest` | Yes | No | No |
| `executable` | No | Yes | No |
| `full` | Yes | Not when authenticated file digests cover the executable | Yes |

`none` is the default. `manifest` is appropriate when another control, such as Windows Defender
Application Control (WDAC), governs implementation execution. `executable` governs DSC-launched
executables but does not authenticate scripts, arguments, or resource identity. `full` binds a
trusted manifest to declared implementation files and executable trust requirements.

An administrator configures the following in the policy settings file. Paths are illustrative
Unix paths; the same settings accept absolute Windows paths.

```json
{
  "resourceTrust": {
    "mode": "full",
    "revocation": "online",
    "allowPlatformTrustedExecutables": true,
    "notary": {
      "ociTrustPolicyFile": "/etc/dsc/trust/trustpolicy.oci.json",
      "blobTrustPolicyFile": "/etc/dsc/trust/trustpolicy.blob.json",
      "trustStoreDirectory": "/etc/dsc/trust/trust-store"
    },
    "publishers": [
      {
        "name": "contoso",
        "resourceTypes": ["Contoso.System/Example"],
        "notaryPolicy": "contoso",
        "authenticodeSubject": {
          "organization": "Contoso",
          "commonName": "Contoso Software",
          "country": "US"
        },
        "intermediateCertificateSha256": [
          "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        ]
      }
    ]
  }
}
```

The fingerprint above is a placeholder for a SHA-256 digest of a DER-encoded certificate. It is
not the interpreter's file hash or a leaf-certificate thumbprint. The referenced Notary policies
also configure trusted roots and explicit signing identities. Keeping the same authorized
intermediate permits leaf rotation; rotating that intermediate requires a policy update.

Administrators can select `manifest` or `executable` by changing only `mode`. Notary settings
are unnecessary for `executable` when every selected executable is verified through Windows
platform trust. Enabling an enforcing mode without its required trust configuration produces
an error, not a fallback to `none`.

### Publishing and consuming a native resource

A publisher prepares the final executable, adds its SHA-256 digest to the manifest's proposed
`integrity` field, then signs the final manifest bytes with a Notary-compatible blob signer.
The detached file is placed alongside the manifest:

```text
example.dsc.resource.json
example.dsc.resource.json.cose.sig
example.exe
```

The manifest contains the usual operations plus the following fragment:

```json
{
  "get": {
    "executable": "example.exe",
    "args": ["get"]
  },
  "integrity": {
    "files": [
      {
        "path": "example.exe",
        "digest": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      }
    ],
    "executables": [
      {
        "name": "example.exe",
        "verification": "file",
        "file": "example.exe"
      }
    ]
  }
}
```

The digest is illustrative. In `full` mode, DSC accepts an unsigned `example.exe` if its bytes
match the digest authenticated by the trusted manifest. In `executable` mode, that digest alone
is insufficient: the executable must have a trusted signature.

OCI publishers sign the digest-pinned platform artifact, not a mutable version tag. Acquisition
preserves the signed OCI documents and implementation bindings so local use can reverify them.
It does not need to resign resources using an installation-specific key.

### A script and an independently serviced interpreter

The following fragment authorizes an OS-trusted PowerShell executable on Windows while hashing
the publisher's script:

```json
{
  "get": {
    "executable": "pwsh",
    "args": ["-NoProfile", "-File", "./example.ps1", "get"]
  },
  "integrity": {
    "files": [
      {
        "path": "example.ps1",
        "digest": "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
      }
    ],
    "executables": [
      {
        "name": "pwsh",
        "verification": "platform"
      }
    ]
  }
}
```

DSC verifies the selected interpreter and the script before starting the process. Replacing the
script fails `full` verification. Updating PowerShell does not require changing the resource
when the replacement interpreter still satisfies Windows trust policy. A Linux or macOS publisher
instead uses a digest-bound interpreter or a Notary-signed interpreter with an authorized publisher;
`platform` verification is not silently mapped to file permissions or package-manager metadata.

For a Windows inbox executable whose signature is in a catalog, DSC verifies the actual file's
catalog membership and the catalog signature. Absence of an embedded signature alone does not
cause rejection.

### Verification failure

If a selected implementation file changes, an operation fails before execution. An illustrative
stderr diagnostic is:

```text
Resource trust verification failed for Contoso.System/Example (get):
example.ps1 does not match the digest authenticated by its manifest.
Effective mode: full; source: policy. Restore the resource or install an authorized release.
```

Existing command exit-code and result-envelope conventions remain in effect. Verification errors
are not resource-defined exit codes or successful results with empty properties.

## Specification

The terms MUST, SHOULD, and MAY express requirements of this proposal.

### Trust model and boundaries

The verifier distinguishes:

- **Integrity**: the bytes match an authenticated digest or a verified signature's subject.
- **Signature validity**: the cryptographic signature, certificate constraints, time checks, and
  required revocation checks succeed.
- **Publisher authorization**: local trust policy authorizes the signer for the resource type.
- **Platform trust**: Windows accepts the executable's Authenticode or catalog signature under
  the applicable OS code-signing policy. This is not resource-publisher authorization.

`full` means a complete authenticated binding for the manifest, DSC-selected entry points, and
the implementation files declared by the publisher. It does not mean every instruction or
transitive dependency is measured. Publishers MUST enumerate resource-owned scripts, modules,
and support files needed for execution, but DSC cannot infer arbitrary dynamic imports,
interpreter startup behavior, downloaded code, or child processes launched by the resource.
Those remain subject to OS execution controls and resource-specific controls.

This design rejects content and executable substitutions that violate the selected mode and
binding. A `file` binding fixes executable identity by digest. `platform` verification and allowed
platform trust in Windows `executable` mode do not bind a token to a particular binary or publisher;
a different OS-trusted binary earlier on `PATH` can satisfy the gate. The design does not sandbox
a trusted resource, guarantee benign behavior, or protect against an attacker able to change the
effective trust policy or the running DSC process. An authorized publisher can still sign malicious code.
Signatures also do not establish that a release is the latest or prevent rollback to a still
authorized older release; version selection and any deployment rollback policy remain separate.

### Settings and authority

`resourceTrust` is a new top-level settings object:

| Field | Type and default | Meaning |
|---|---|---|
| `mode` | `none`, `manifest`, `executable`, or `full`; default `none` | Verification requirements |
| `revocation` | `online` or `offline`; default `online` | Whether verifiers may retrieve revocation evidence |
| `allowPlatformTrustedExecutables` | Boolean; default `true` | Permit Windows platform trust as executable evidence |
| `notary.ociTrustPolicyFile` | Optional absolute path | Notary OCI trust policy |
| `notary.blobTrustPolicyFile` | Optional absolute path | Notary blob trust policy |
| `notary.trustStoreDirectory` | Optional absolute path | Notary named trust-store root |
| `publishers` | Array; default empty | Authorized Notary policies and Windows signer identities for DSC resource types |

Every publisher entry has a unique nonempty `name`, a nonempty `resourceTypes` array, and at
least one of `notaryPolicy` or `authenticodeSubject`. `notaryPolicy` names a Notary policy.
`authenticodeSubject` constrains a Windows executable signing certificate: `organization` is
required, while `commonName` and `country` are optional. Each specified attribute MUST match
exactly one decoded subject attribute, case-sensitively; missing or repeated attributes fail.
It does not authorize manifest signatures.

An optional nonempty `intermediateCertificateSha256` array further constrains either mechanism.
Resource types are exact DSC fully qualified types, compared using DSC's resource-type comparison
rules; this version introduces no type-pattern syntax. Digests contain `sha256:` followed by 64
lowercase hexadecimal characters. Unknown fields and invalid values are configuration errors.

All fields are one atomic policy object, not independently merged leaf values. DSC uses the
entire object from the highest-precedence allowed source that defines it: policy, user,
machine, then code defaults. This is a deliberate exception to ordinary settings leaf merging,
preventing a lower-trust source from adding a publisher or changing revocation behavior under a
policy-selected mode. A source containing an empty object selects documented defaults, including
`none`; administrators requiring enforcement MUST therefore define the complete policy object.

Workspace settings, environment variables, CLI arguments, configuration documents, manifests,
and discovery output MUST NOT define or override `resourceTrust`. An attempted definition in
one of these sources is an explicit configuration error. Existing settings-file ignore controls
can skip preference sources but MUST NOT skip policy. A machine preference is not an enforcement
boundary against a user who controls user preferences; administrators requiring that boundary
MUST use policy.

Trust files are local inputs provisioned independently of the resource. Relative paths, network
URLs, UNC/network paths, and symlinks in configured trust paths are rejected. The effective
source's protection requirements apply to the policy files, certificates, and their containing directories:
policy/machine trust material cannot be writable by unprivileged users; user material cannot
be writable by other users. DSC MUST validate this before reading it. Policy load or validation
failure MUST stop the command, not expose a lower-precedence policy.

DSC MUST expose the effective mode and source through existing settings inspection. Trust-policy
configuration is validated before invoking discovery helpers or resources. Missing applicable
evidence is an operation failure when the corresponding subject is selected; an empty publisher
list cannot authorize any Notary-signed resource.

### Notary verification profile

This proposal uses the Notary specifications at [revision d4b62b9][notary-revision], including
their [blob signing and verification workflow][notary-workflow]. Blob signing is a specified
Notary capability, but not every released Notation tool or library implements it. Implementation
MUST select and document a conforming verifier with this capability; accepting only OCI signatures
is not sufficient for the local-file profile. This RFC does not prescribe a Rust crate, external
CLI dependency, or undocumented Notation command.

DSC MUST support the JWS and COSE envelopes, signature algorithms, certificate requirements,
and signing schemes required by that specification. Required unknown critical attributes or
unsupported required verification plugins cause verification failure. Resource-supplied metadata
MUST NOT trigger plugin installation or execution; this initial profile does not load external
verification plugins.

For an enforcing verification, the selected Notary policy MUST use `strict` verification and no
overrides that weaken it. DSC MUST reject `audit`, `permissive`, and `skip` policies for that
verification. Timestamp trust stores and trusted identities are configured in Notary policy,
not inferred from a signature's certificate attachments.

After signature verification, at least one configured DSC publisher entry MUST authorize both
the resource type and the applicable Notary policy name. Blob verification explicitly selects
that policy by name; it MUST NOT fall back to a global blob policy. OCI verification follows
Notary registry-scope selection, then checks that the selected policy name is authorized for the
resource type. The original repository context is retained for local revalidation.

`trustedIdentities` MUST explicitly constrain the signing identity; the wildcard `*` is not
accepted in this DSC profile. If an entry specifies intermediate fingerprints, the validated
signer chain MUST contain at least one matching intermediate certificate in addition to passing
Notary verification. A matching leaf or root is not sufficient. This is an extra DSC authorization
constraint, not a replacement for Notary chain validation or a request to put intermediates into
Notary root stores.

Intermediate pinning is optional because some providers share intermediates across customers.
Where used, it MUST be combined with the explicit signing identity. The policy owner is responsible
for selecting constraints identifying the intended publisher. Leaf rotation succeeds only when
all other identity, chain, time, and revocation requirements still hold. Overlapping authorized
intermediates support planned rotation without trusting every customer of a shared root.

### Authenticating local manifests

For a manifest named `<manifest>`, detached signatures have the exact names
`<manifest>.jws.sig` and `<manifest>.cose.sig`. Both MAY be present. Each contains one standard
Notary blob envelope; its payload's target descriptor MUST match the manifest's raw bytes,
byte length, and media type (`application/json` or `application/yaml`).
The blob digest algorithm follows Notary's signing-key algorithm selection requirements, not
the fixed SHA-256 implementation-file inventory described below.

No JSON/YAML canonicalization, newline normalization, encoding conversion, or property reordering
occurs before digest verification. A formatting change requires resigning. Signature files are
not part of the signed manifest and cannot make the manifest self-referential.

DSC can parse bounded, untrusted metadata to identify candidate types and policies, but MUST NOT
evaluate conditions, expressions, schema commands, or discovery hooks before the applicable trust
gate. The final parsed identity MUST be read from the same authenticated bytes used for verification.
Author, version, or publisher strings in an unverified document do not confer trust.

A bundle signature authenticates the exact whole bundle, including all entries. Each selected
entry must be authorized for its own resource type. Splitting a bundle produces new bytes and
requires signing the resulting files or binding them through a signed OCI artifact. An extracted
entry cannot inherit a detached signature over the original bundle.

Inline configuration resources and manifests supplied by an extension have no implied detached
signature. In `manifest` or `full` mode they MUST retain a verifiable binding to authenticated
source bytes, or fail with missing provenance. Signing an adapter or extension does not
automatically sign arbitrary manifests it returns.

### OCI distribution and local evidence

The subject is the digest-pinned platform artifact defined by the distribution RFC. A signature
on its multi-platform index alone is insufficient in this initial profile: the platform artifact
MUST have its own authorized Notary signature. Its verified descriptors bind the exact resource
manifest and implementation ZIP; registry tags and annotations are not authorization.

Acquisition MUST verify the platform artifact signature and every referenced layer digest before
installing it when manifest trust is required. It MUST preserve an OCI image-layout evidence
directory containing the original platform artifact bytes, signature manifests/envelopes, and
referenced blobs, including the implementation ZIP. The selected digest and original repository
are retained in an adjacent provenance record. These storage requirements extend, rather than
silently redefine, the distribution RFC's unsigned cache design.

The proposed evidence location is `<manifest-directory>/.dsc-trust/`, shared by manifests
installed in the same package/version directory. Each manifest MUST have a provenance record
named `.dsc-trust/<manifest-file-name>.provenance.json` relative to its directory, where
`<manifest-file-name>` is the manifest's basename, including its extension. All records refer
to the shared `oci` image layout, which MUST retain every referenced subject and blob.
Acquisition and repair MUST preserve sibling records and their referenced evidence. Each record
has the following shape; values below are illustrative:

```json
{
  "version": "1.0",
  "repository": "registry.example.com/dsc/resource/contoso.system.example",
  "subjectDigest": "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
  "manifestLayerDigest": "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
  "layout": "oci"
}
```

This record is an untrusted locator, not a cached successful verdict. Only the fixed relative
`oci` layout is permitted; paths cannot escape `.dsc-trust`. The verifier MUST locate the subject
by digest, verify its signature under the named repository's policy, and prove that the local
manifest bytes match its referenced manifest layer. Registry context itself is not signed by
standard Notary signatures: an authorized signer for the resource type is still mandatory.
If an administrator requires repository-origin authenticity beyond this portable signature
model, acquisition must be controlled separately; changing a locator cannot create such a claim.

For `full` enforcement, the signed manifest MUST additionally contain the implementation
inventory defined below. The ZIP layer digest alone does not prove that a subsequently modified
extracted executable matches the archive. Local execution MUST remeasure the inventory files.
The preserved ZIP permits complete acquisition-evidence validation without network access.

Copying a local resource MUST preserve its detached signature or OCI evidence. Deleting evidence
fails closed when needed. Extraction or cache metadata never serves as a trusted verdict.
Acquisition failure MUST leave an existing installation intact. `none` and `executable` do not
make successful acquisition a manifest-authentication claim.

### Platform-specific manifest materialization

A shared source manifest is an authoring input, not a single signed inventory for all platforms.
For example, `Microsoft/OSInfo` can use one source manifest while its `osinfo` executable has
different bytes on `linux-amd64` and `linux-arm64`. Producers MUST materialize a manifest for
each explicit target platform before signing or binding it. Platform identifiers and supported
targets follow the distribution RFC; OS-only selection is insufficient for architecture-specific
inventories.

The producer MUST finish building and applying any native signatures to implementation files
before computing their inventory digests. Bundle decomposition, executable-name normalization,
and any other manifest transformations MUST also precede signing the generated manifest.
Inventory paths and executable bindings describe the final installed layout, not source-tree
or staging paths. Each generated manifest contains only that target's inventory and bindings;
the existing unconditional requirement to verify every inventory file still applies.

Producers MUST isolate generation and preparation by target platform. For example, the
`linux-amd64` and `linux-arm64` staging directories can each contain a generated
`resource-manifests/Microsoft.OSInfo.dsc.resource.json` without overwriting one another.
The distribution RFC's `All` and OS-specific package definitions continue selecting package
membership, but manifest input paths MUST resolve within the selected target's generated
manifest staging root. This extends preparation with target-specific inputs; it does not
change publication's preservation of standalone manifest bytes. Missing target-specific input
MUST fail preparation rather than fall back to another target or the unsigned source template.

For detached local distribution, the producer MUST sign the final generated manifest and
distribute its matching implementation and sidecar together. For OCI distribution, the producer
MUST place the final generated manifest in the selected platform artifact and sign that artifact;
a separate blob signature is optional. A signature over a shared source manifest or bundle
MUST NOT be reused as evidence for generated bytes.

Packaging and publication MUST preserve the finalized manifest bytes. Prepared directories
retain their explicit target platform as required by the distribution RFC; publication MUST
select the corresponding prepared directory without regenerating or rewriting its manifest.
Changing implementation bytes after inventory generation requires regenerating the inventory
and signing or binding the resulting manifest again. Changing finalized manifest bytes likewise
requires new signature evidence. Runtime verification needs no new platform selector: each
installed manifest authenticates the implementation files distributed with that variant.

### Binding implementations in the manifest

`integrity` is a new optional manifest object, required in `full` mode for any external
implementation. It is authenticated as part of the manifest. The same object applies to native
resource, adapted-resource, action, and extension manifests where those subjects invoke code.
An implementation must update the corresponding schema versions before accepting this field;
it cannot be added to a schema that rejects unknown fields without a compatibility decision.

| Field | Requirements |
|---|---|
| `files` | Array of objects with required `path` and `digest` strings; default empty |
| `executables` | Array of executable bindings; default empty |

File paths are relative to the manifest directory, use `/` separators, and name regular files.
Absolute paths, empty components, `.` or `..` components, directory entries, symlinks, Windows
alternate data streams, and paths escaping that directory are rejected. Duplicate or
platform-equivalent paths are invalid. Each digest is `sha256:` followed by 64 lowercase
hexadecimal characters and covers every byte, including PE content outside Authenticode's
signed regions. The inventory MUST NOT include its own manifest or detached signature.

Every inventory file MUST be verified before an operation, even if that operation does not
consume all files. A resource can list unsigned scripts, modules, schema files, or other
support files: their trust derives from the authenticated inventory, not from their extension.
An unsigned manifest's inventory cannot establish trust.

Each executable binding has a required unique `name` matching an operation's executable token
and exactly one `verification` choice:

| `verification` | Additional fields | Requirement |
|---|---|---|
| `file` | Required `file`, naming an inventory path | Selected executable must be that inventory file and match its digest |
| `publisher` | Required `publisher`, naming a configured publisher entry | Selected executable has a signature authorized by that entry |
| `platform` | No additional fields | Selected executable passes Windows platform verification and effective policy permits it |

Unknown fields and conflicting or missing fields are invalid. Every launchable executable
token in a selected manifest, including schema/validation commands, adapter discovery commands,
and JSON-RPC entry points, MUST have a binding in `full` mode. Reusing the same token shares its
binding. Built-in operations with no external process require no executable entry.

`publisher` uses the selected resource type to constrain the configured publisher entry. It
verifies the executable's own `.jws.sig` or `.cose.sig` file against `notaryPolicy`, or on Windows
an Authenticode/catalog signature against `authenticodeSubject` and any intermediate constraints.
At least one configured mechanism must succeed completely. The signed manifest may name an
already authorized publisher but cannot add trust anchors or authorize a new identity.
`platform` is deliberately weaker publisher binding, allowing serviced system tools or
interpreters; it requires both the signed manifest's choice and administrator permission.

For `file`, DSC resolves the executable to the specified inventory file, not to an arbitrary
same-named file on `PATH`. For other choices, DSC resolves the executable using effective DSC
search rules, verifies that exact file, and launches its absolute path without a second search.

Publisher-owned entry scripts and support files MUST be inventoried in `full` mode even when the
interpreter uses `platform` or `publisher` verification. Arguments and literal inline code are
authenticated by the manifest; configuration-supplied arbitrary code and undeclared dynamic
dependencies are not. Publishers SHOULD disable unnecessary profile loading and avoid fetching
executable code at runtime. DSC MUST describe this limit rather than claim to inspect the
interpreter's behavior.

### Windows executable verification

Windows verification MUST use `WinVerifyTrust` with `WINTRUST_ACTION_GENERIC_VERIFY_V2`, no UI,
and the effective revocation requirements. It MUST treat only a successful trust result as
success, inspect any additional publisher constraints, and release verification state.
The [Microsoft PE verification example][windows-pe] illustrates the API, not the complete DSC
policy: its disabled revocation checks and sample return handling MUST NOT be copied as policy.

DSC MUST support both embedded Authenticode and catalog-signed files. For a catalog candidate,
it computes the member hash with the Windows catalog hashing APIs, enumerates applicable catalogs
using [CryptCATAdminEnumCatalogFromHash][windows-catalogs], and verifies the member through
`WinVerifyTrust` with `WTD_CHOICE_CATALOG` and [WINTRUST_CATALOG_INFO][windows-catalog-info].
Verifying the catalog alone without proving membership of the selected file is insufficient.

Catalog discovery does not install a new catalog or trust certificate. A rejected embedded
signature is not itself proof of success or an excuse to skip verification; an independent
valid catalog signature MAY satisfy policy. Explicit OS distrust of the file MUST NOT be bypassed
by selecting another signature. If multiple embedded signatures or catalogs exist, at least one
must meet every applicable constraint, and none may override an explicit applicable distrust.

For a `publisher` binding using `authenticodeSubject`, DSC MUST obtain the signer from the
successfully validated embedded or catalog signature, check the configured subject attributes,
and apply any intermediate fingerprints to that signer's validated chain. Extracting a certificate
or matching its displayed publisher name without signature and chain verification is insufficient.
This permits an organization's Windows leaf certificates to rotate while retaining the configured
identity/intermediate constraints; it does not treat an OS-trusted shared root as that organization.

`platform` accepts Windows code-signing trust without requiring the resource's publisher to
have signed the executable. It therefore does not pin the shared root of an artifact-signing
service as a resource publisher. Administrator-controlled OS trust policy, including servicing
and enterprise controls, remains authoritative for this explicit delegation.

Authenticode and catalog hashing do not necessarily cover every raw PE byte. Platform verification
has the OS signing format's coverage; exact-byte binding requires an inventory hash as well.
This RFC does not add native macOS code-signing or Linux package-signature verification.
On those systems, required executable signatures use detached Notary evidence.

### Time, revocation, and offline use

An unexpired certificate and a matching subject string are not sufficient. Verifiers MUST enforce
the selected signature format's chain, algorithm, purpose, time, signature-expiry, and revocation
requirements. An unauthenticated signing-time assertion cannot make an expired certificate valid.
A verified timestamp or signing-authority scheme can establish the time evidence allowed by the
relevant standard; it does not override explicit signature expiry or applicable revocation.

For `notary.x509` signatures intended to remain usable after the signing certificate expires,
publishers MUST include an RFC 3161 timestamp countersignature, and administrators MUST configure
a trusted `tsa` store in the applicable Notary policy. Without this trusted timestamp, verification
uses the current time and fails after leaf expiry even if the intermediate remains authorized.
Acceptance tests MUST cover expired signing leaves with and without a trusted timestamp.

`online` allows retrieval of chain and revocation evidence. A required check that cannot establish
status fails with an indeterminate-revocation diagnostic; network failure is not a trusted result.
`offline` prohibits network retrieval, but still requires sufficient locally available, current
revocation evidence and trust material. It is not a revocation-disable switch. A deployment
without sufficient evidence must refresh it or choose a non-enforcing mode outside policy.

Implementation MUST document which checks the selected Notary verifier performs and supply the
additional checks required by this profile. It MUST NOT claim conformance if the backend cannot
distinguish valid, revoked, and indeterminate results. Required unsupported platform capabilities
produce explicit errors rather than downgrade the mode.

### Enforcement outcomes

| Evidence or condition | `none` | `manifest` | `executable` | `full` |
|---|---|---|---|---|
| No manifest signature/evidence | Allow | Reject | Allow | Reject |
| Manifest evidence invalid or unauthorized | No trust check | Reject | No manifest trust check | Reject |
| Executable unsigned, but authenticated inventory hash matches | Allow | Allow | Reject | Allow with `file` binding |
| Executable has required trusted signature | Allow | Allow | Allow | Allow only with declared binding and trusted manifest |
| Declared implementation file changed | No trust check | No implementation check | No inventory check | Reject |
| Required trust check unsupported or indeterminate | Not applicable | Reject affected manifest | Reject affected executable | Reject |

`Allow` in this table means the trust gate permits further ordinary validation, not that invalid
resource syntax or OS execution restrictions are bypassed. `none` does not opportunistically
verify signatures or fail because a stale sidecar exists, preserving default compatibility.
`manifest` intentionally does not enforce implementation hashes. `executable` does not trust a
publisher or a hash because an unsigned manifest mentions it.

In `executable` mode, a Windows executable can satisfy the gate through allowed platform trust.
If platform trust is disabled, an authorized Windows publisher constraint can still satisfy it.
Otherwise a detached Notary signature must be authorized for the selected resource type.
`full` requires the declared binding; an unrelated but OS-trusted replacement cannot substitute
for a digest-bound executable.

Multiple detached signatures or OCI referrers permit rotation. At least one signature MUST
satisfy every applicable requirement; failed candidates MUST NOT populate a successful trust
cache. A bad extra signature does not veto an otherwise authorized signature. Explicit policy
or OS distrust remains a veto. Revoking a publisher removes that authorization even when the
resource previously verified.

### Discovery, invocation, and avoiding bypasses

Static discovery MAY inspect unauthenticated bytes for candidate selection without executing
anything. In modes requiring manifest trust it MUST authenticate a candidate before evaluating
its conditions or using executable-backed discovery. Rejected candidates emit actionable
diagnostics and are excluded from ordinary usable-resource listings. A direct operation selecting
a rejected identity MUST report trust failure, not silently select a different version or return
only "resource not found".

The trust gate applies before all external execution: get, set, test, delete, export, resolve,
what-if, validation, executable schema retrieval, adapter listing, and persistent JSON-RPC startup.
An adapter's own trust does not authenticate the code of adapted resources. Adapted resource
evidence and implementation files MUST be checked independently; an adapter unable to expose
the necessary authenticated binding cannot provide `full` assurance and MUST fail in that mode.

Actions, extension discovery, and extension secret providers MUST use the same gate when
DSC launches them; leaving them unchecked would let discovery execute code before resource
enforcement. Their type identities use the same publisher authorization mechanism. A declarative
configuration resource authenticates its source when manifest trust is required, then subjects
each nested resource to the effective mode. It is not exempt because it lacks an executable.
These requirements do not imply trust in arbitrary child code a verified process later launches.

Verification MUST NOT invoke the subject to obtain its own signature, executable path, schema,
or trust metadata. Execution fallback paths MUST NOT retry using an unverified transport or
alternate executable after a verification error.

DSC MUST carry authenticated source provenance from discovery to invocation instead of treating
an already parsed manifest object as proof. It MUST resolve and verify the actual executable,
preserve authenticated arguments, and detect relevant file changes before launch. File reads
MUST use opened file identities; detect replacement and mutation during verification. Where
supported, retain handles that prevent replacement through process creation. Where that cannot
be guaranteed, use a protected, verified execution snapshot or reject enforcement for that launch.
Rehashing an attacker-writable path followed by launching the path is not a sufficient guarantee.
Signed files read later by an interpreter also require a protected snapshot or equivalent
protection for the operation's duration. Snapshot paths MUST preserve manifest-relative layout
and working-directory semantics; if this is impossible, fail rather than rewrite the resource's
behavior silently. This is an implementation requirement, not a claim that current DSC already
provides a race-free launch mechanism.

Trust caches MUST be process-local in the initial implementation and store successful results
only. Reuse requires unchanged manifest/evidence bytes, executable and inventory file identities
and bytes, effective policy/trust-store generation, security context, and unexpired time and
revocation evidence. A cache MUST NOT rely on path, size, or modification time alone.
Persistent JSON-RPC processes are bound to that verified snapshot and generation. Before another
request, changed trust requirements or expired evidence require revalidation; failure terminates
reuse before dispatch. Restarted processes always pass the launch gate again.

### Diagnostics, compatibility, and rollout

Failures MUST identify the resource type, operation, failed subject, effective mode and settings
source, and a reason distinguishing missing evidence, malformed evidence, digest mismatch,
unauthorized publisher, revoked/expired signature, unavailable capability, and indeterminate
revocation. Diagnostics use existing localization and tracing conventions and MUST NOT expose
secrets in resource inputs. Ordinary resource output shapes do not change.

Resources without new fields or signatures continue working under `none`. Administrators opt in
to enforcement; this RFC proposes no date for changing that default. Older engines may reject
the new manifest field, so publishers MUST declare an appropriate new manifest schema and engine
compatibility rather than assume old engines will ignore `integrity`.

Rollout first establishes policy/schema definitions and verifier conformance, then local blob
and Windows verification, then OCI evidence preservation and all execution-path gates.
An implementation MUST NOT advertise a mode as supported until every applicable gate is enforced.
A platform with an incomplete required verifier reports unsupported enforcement rather than
pretending another mode provides equivalent assurance.

The implementation acceptance matrix MUST cover at least:

| Scenario | Required result |
|---|---|
| Existing unsigned resource under `none` | Unchanged behavior |
| Unsigned manifest under `manifest` or `full` | Rejected before condition/schema execution |
| Reformatted manifest or modified bundle entry | Signature/binding failure |
| Shared source materialized for amd64 and arm64 with different executable bytes | Each generated inventory verifies its own target's final implementation |
| Generated manifest paired with another target's different executable bytes | Digest verification fails |
| Generated manifest changed after detached signing or OCI binding | Signature/binding verification fails |
| Same resource identity and manifest basename prepared for multiple targets | Target-scoped staging preserves each variant and publication selects the explicit target |
| Target-specific generated manifest missing | Preparation fails without using another target's variant or the source template |
| Unsigned executable matching a trusted inventory | Accepted in `full` with `file`; rejected in `executable` |
| Modified script with a valid OS-trusted interpreter | Rejected in `full` |
| Serviced interpreter with valid Windows trust | Accepted by declared `platform` binding |
| Catalog-signed inbox executable, no embedded signature | Accepted after member and catalog verification |
| Trusted catalog without selected-file membership | Rejected |
| Rotated leaf under authorized identity/intermediate | Accepted; unrelated identity under shared root rejected |
| Missing, revoked, expired, or indeterminate required evidence | Distinct fail-closed diagnostics |
| Offline execution with adequate retained evidence | Accepted; missing/currentness-insufficient evidence rejected |
| Workspace/environment/CLI attempt to weaken policy | Configuration error; policy remains effective |
| OCI cache with altered manifest, locator, extracted file, or signature | Cannot establish unauthorized trust |
| Adapter, extension, action, schema, or JSON-RPC fallback | Same gate; no unverified fallback |
| Executable replacement or inventory mutation during launch | Prevented or rejected before unverified execution |
| Reused process after policy change or evidence expiry | Revalidated or stopped before next request |

### Design questions for implementation review

The proposal selects behavior above rather than leaving enforcement semantics to individual
backends. Implementation review still needs to demonstrate a conforming cross-platform Notary
backend, preserved-evidence interoperability, and protected execution snapshots for supported
platforms. These are release gates, not permission to weaken requirements.

Notation and Notary specifications evolve independently. Before implementation, maintainers
should record the exact supported specification revision and verifier versions, and validate
interoperability against independently generated JWS, COSE, blob, OCI, and timestamp fixtures.
A later revision can add native platform verifiers, richer identity selectors, signing helpers,
or explicit dependency-closure measurement without changing what this initial profile claims.

## Alternate Proposals and Considerations

### Hashes without signatures

Hashes detect changes only when the expected hash has an authenticated source. An attacker who
can replace an unsigned manifest can replace its hashes. Authenticated hashes are useful for
publisher-owned binaries and scripts but impose updates for independently serviced interpreters.

### Pin every leaf certificate or trust a shared root

Leaf pinning breaks routine short-lived certificate rotation. Shared-root trust alone authorizes
unrelated customers. Explicit signer identity plus optional intermediate constraints balances
rotation and publisher boundaries. Intermediates also rotate and can be shared, so pinning them
alone is not a universal identity solution.

### Rely only on OS execution controls

WDAC and equivalent controls are valuable, especially for transitive execution DSC cannot observe.
They do not necessarily authenticate JSON/YAML resource manifests or bind resource identity to
an executable and arguments. The `manifest` mode explicitly supports complementary deployment.
The `executable` mode deliberately offers a narrower assurance than script/content authentication.

### Use Authenticode for every manifest

Windows catalog signing can cover files that do not support embedded Authenticode, but requiring
Windows-specific evidence for JSON/YAML would not provide a portable resource format. This design
uses Notary for manifests and supports Windows embedded/catalog verification for executables.
It does not introduce an embedded JSON signature or custom canonicalization scheme.

### Sigstore, cosign, and SBOMs

The issue discussion identifies Sigstore/cosign as an alternative with OCI and attestation
integration. This RFC selects the subsequently requested Notary model, not simultaneous,
interchangeable trust systems. Adding another verifier requires an explicit mapping of identity,
offline evidence, expiry, revocation, and policy behavior rather than accepting any available
signature format.

An SBOM can help identify dependencies and vulnerabilities but is neither an executable trust
decision nor proof that installed bytes match it. Signing and binding an SBOM to the same OCI
subject is complementary future work; an SBOM is not required by this RFC.

### Trust acquisition once or require signatures on all files

A download-time success flag does not protect a writable extracted installation. Retained
verifiable evidence plus invocation-time file binding does. Signing every script independently
is unnecessary when its exact bytes are hashed in an authorized signed manifest; requiring it
would complicate interpreted resources without improving that binding.

## Related work items

- [#327: Signing resource manifests][issue] - Source requirements and discussion of interpreters,
  certificate rotation, four enforcement modes, Windows signing, and Notary.
- [#92][oci-issue] - OCI resource distribution context referenced by the signing discussion.
- [Publishing, Discovering, and Caching DSC Resource Artifacts][distribution-rfc] - Defines
  platform artifacts and acquisition integrity, with publisher trust explicitly separate.
- [Notary Project signature specification][notary-signatures] and
  [trust store and trust policy specification][notary-trust] - Portable evidence and verification.
- [Microsoft PE signature verification example][windows-pe] and
  [Windows catalog member verification][windows-catalog-info] - Windows verification APIs.

[issue]: https://github.com/PowerShell/DSC/issues/327
[oci-issue]: https://github.com/PowerShell/DSC/issues/92
[distribution-rfc]: RFCNNNN-resource-artifact-distribution.md
[notary-revision]: https://github.com/notaryproject/specifications/tree/d4b62b949228911bd5e62da4f5f8dd38682d293a
[notary-signatures]: https://github.com/notaryproject/specifications/blob/d4b62b949228911bd5e62da4f5f8dd38682d293a/specs/signature-specification.md
[notary-trust]: https://github.com/notaryproject/specifications/blob/d4b62b949228911bd5e62da4f5f8dd38682d293a/specs/trust-store-trust-policy.md
[notary-workflow]: https://github.com/notaryproject/specifications/blob/d4b62b949228911bd5e62da4f5f8dd38682d293a/specs/signing-and-verification-workflow.md
[windows-pe]: https://learn.microsoft.com/en-us/windows/win32/seccrypto/example-c-program--verifying-the-signature-of-a-pe-file
[windows-catalogs]: https://learn.microsoft.com/en-us/windows/win32/api/mscat/nf-mscat-cryptcatadminenumcatalogfromhash
[windows-catalog-info]: https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_catalog_info

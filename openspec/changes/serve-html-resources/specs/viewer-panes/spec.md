## MODIFIED Requirements

### Requirement: HTML resource supplement
With `viewer-html-assets-v1` the window SHALL verify each trusted HTML file version by a separate `viewer.read.htmlAssets` read giving the exact document path, documentVersion, directory root and static relative sources, even when empty. The service SHALL return a versioned chunked JSON map of permitted sources to base64 bytes. A running document MAY use relative script sources and stylesheets, raster images and fonts referenced in CSS. The source and its annotation and review versions SHALL remain unchanged.

With `viewer-html-assets-v2` the window SHALL verify the document with empty sources and then read each resource by itself: `htmlAssets.file` names one relative source and the most bytes to return, and the answer SHALL be the file's bytes in the chunks and with the version of an ordinary file, also `viewer.unchanged` for `ifVersion`. Every chunk SHALL verify the document's version again. The refusal of one resource SHALL NOT keep the document from running. The document SHALL start once each of its resources is there or refused. For a new version of the document the window SHALL transfer only those again that have changed. The pane SHALL name the resources that are missing and why. A host without this capability SHALL be asked for the map.

Without either capability HTML SHALL stay inert.

#### Scenario: An older host
- **WHEN** the host lacks support for HTML resources
- **THEN** the window reads only the document and shows it without running scripts

#### Scenario: A local report
- **WHEN** a trusted report links a script and a stylesheet containing a relative font reference, and also a missing image
- **THEN** the running view receives the script, stylesheet and font, the pane names the missing image, and the source still contains the original references

#### Scenario: A replaced file
- **WHEN** the HTML version changes before its supplement is read
- **THEN** the service rejects the read and the pane does not start that version

#### Scenario: A report with many screenshots
- **WHEN** a trusted report on a host with `viewer-html-assets-v2` shows 13 images of 600 KiB each
- **THEN** all of them appear

#### Scenario: One file too many
- **WHEN** a report's resources exceed what one document may hold
- **THEN** it runs with those that fit, and the pane names the others with the limit

#### Scenario: A report that is edited
- **WHEN** the text of a running report changes and its images do not
- **THEN** the new version runs with the images that the window already has, after the service has confirmed their versions

# Data Model: Infinite Drawing Notebook

## Entities

- Notebook
  - id: string
  - title: string
  - created_at: datetime
  - metadata: map

- Page/View
  - id: string
  - notebook_id: string
  - viewport_transform: matrix
  - created_at: datetime

- VectorObject
  - id: string
  - page_id: string
  - type: enum (path, shape, text, group)
  - geometry: path/mesh data
  - styles: object
  - z_index: int

- ExportJob
  - id: string
  - user_id: string
  - region: bbox
  - format: enum (svg,pdf,png)
  - status: enum
  - created_at: datetime

## Relationships

- Notebook 1..* Page
- Page 1..* VectorObject

## Notes

- Geometry storage format TBD: efficient vector serialization (binary/compact) for large canvases is recommended.

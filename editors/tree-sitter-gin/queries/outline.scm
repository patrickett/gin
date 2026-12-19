(bind_statement
  name: (identifier) @name) @item

(declare_statement
  name: (type_identifier) @name) @item



(use_statement
  module: (_) @name) @item

(unassigned_binding
  name: (identifier) @name
  (parameters)) @item

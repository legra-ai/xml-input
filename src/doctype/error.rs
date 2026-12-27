//! What is wrong with a document type declaration or a use of it.

/// A declaration that cannot be read, or a reference that it does not allow.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DoctypeError {
    /// The text is not what XML 1.0 allows.
    #[error("invalid XML: {0}")]
    Syntax(&'static str),
    /// The text is valid, but cannot be read.
    #[error("unsupported XML: {0}")]
    Unsupported(&'static str),
    /// The document uses an entity that is not in it.
    #[error("XML entity {name} is external, and nothing external is ever fetched")]
    ExternalEntity {
        /// The entity, which another one may have referred to.
        name: String,
    },
    /// The document uses an entity that it does not declare itself. Its
    /// DOCTYPE names an external DTD or refers to a parameter entity, which
    /// may declare it.
    #[error("undeclared XML entity: the external DTD and parameter entities were not read")]
    ExternalSubset,
    /// Entities refer to one another in too long a chain.
    #[error("XML entity references nest deeper than {limit}")]
    DepthLimit {
        /// The longest chain that is followed.
        limit: usize,
    },
    /// The text of the entities and defaults, or what they add to the
    /// document, is too long.
    #[error("expanded XML entity text exceeds {limit} bytes")]
    ExpansionLimit {
        /// The most bytes allowed.
        limit: usize,
    },
    /// The attributes of one start tag expand to more than the caller allows.
    #[error("the attributes of a start tag expand to more than {limit} bytes")]
    TagLimit {
        /// The limit that the caller gave.
        limit: usize,
    },
}

/// Why a document type declaration cannot be read, and where.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{error}, {offset} bytes into the document type declaration")]
pub struct InvalidDoctype {
    /// How many bytes of the text were read when the error showed. An error
    /// in the text of an entity is at its name, and one in a default at that.
    pub offset: usize,
    /// What is wrong there.
    #[source]
    pub error: DoctypeError,
}

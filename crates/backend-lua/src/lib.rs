use mlua::{Function, Lua, chunk};

wit_bindgen::generate!({
    world: "backend",
    path: "../../wit",
});

struct Component;

impl Guest for Component {
    fn init() -> ::core::result::Result<Initial, _rt::String> {
        Ok(Initial {
            background: (50, 168, 82, 255),
        })
    }

    fn keycode() -> ::core::result::Result<Option<u32>, _rt::String> {
        todo!()
    }

    fn tick() -> ::core::result::Result<comp::config::types::Scene, _rt::String> {
        let lua = Lua::new();
        let globals = lua.globals();

        lua.load(chunk! {
        function greet(name)
            return "Hello from Lua, " .. name .. "!"
        end
        })
        .exec()
        .unwrap();

        let greet: Function = globals.get("greet").unwrap();
        let message: String = greet.call("ili").unwrap();

        Err(message)
    }
}

export!(Component);

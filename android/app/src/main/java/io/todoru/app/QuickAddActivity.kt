package io.todoru.app

import android.app.Activity
import android.os.Bundle
import android.view.Gravity
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.TextView

class QuickAddActivity : Activity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_quick_add)

        window?.apply {
            setLayout(WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.WRAP_CONTENT)
            setGravity(Gravity.CENTER)
            setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE)
        }

        val input = findViewById<EditText>(R.id.quick_add_input)
        val submit = findViewById<TextView>(R.id.quick_add_submit)

        fun commit() {
            val text = input.text?.toString()?.trim().orEmpty()
            if (text.isNotEmpty()) {
                val store = TodoruStore(this)
                store.createLocal(text)
                TodoruWidgetProvider.notifyAllWidgets(this)
                FloatingEdgeService.notifyRefresh(this)
                SyncWorker.enqueueNow(this)
            }
            finish()
        }

        input.requestFocus()
        input.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_DONE) {
                commit()
                true
            } else {
                false
            }
        }
        submit.setOnClickListener { commit() }
    }
}
